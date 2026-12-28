//! Encoders that make small files in every supported format. Nothing is read
//! from disk, so the tests run anywhere.
#![allow(dead_code, unreachable_pub)]

use std::num::{NonZeroU8, NonZeroU32};
use std::path::PathBuf;

use flacenc::component::BitRepr;
use flacenc::error::Verify;
use hound::{SampleFormat, WavSpec, WavWriter};
use mg_core::testsignal::{chirp, sine};
use rust_motion_aacenc::AacEncoder;
use shine_rs::{Mp3EncoderConfig, StereoMode, encode_pcm_to_mp3};
use tempfile::TempDir;

/// A folder that deletes itself, and a file in it with the given contents.
pub fn file(name: &str, bytes: &[u8]) -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    std::fs::write(&path, bytes).unwrap();
    (dir, path)
}

/// Interleaved stereo that is different at every moment and on each side, so
/// that a shifted, swapped or repeated part cannot go unnoticed.
pub fn song(seconds: f64) -> Vec<f32> {
    let left = chirp(200.0, 2_000.0, 0.5, seconds);
    let right = sine(330.0, 0.25, seconds);
    left.into_iter()
        .zip(right)
        .flat_map(|(l, r)| [l, r])
        .collect()
}

pub fn to_i16(samples: &[f32]) -> Vec<i16> {
    samples
        .iter()
        .map(|s| (s * 32_768.0).round() as i16)
        .collect()
}

pub fn wav(samples: &[f32], channels: u16, rate: u32) -> Vec<u8> {
    let spec = WavSpec {
        channels,
        sample_rate: rate,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    let mut bytes = std::io::Cursor::new(Vec::new());
    let mut writer = WavWriter::new(&mut bytes, spec).unwrap();
    for sample in to_i16(samples) {
        writer.write_sample(sample).unwrap();
    }
    writer.finalize().unwrap();
    bytes.into_inner()
}

pub fn wav_f32(samples: &[f32], channels: u16, rate: u32) -> Vec<u8> {
    let spec = WavSpec {
        channels,
        sample_rate: rate,
        bits_per_sample: 32,
        sample_format: SampleFormat::Float,
    };
    let mut bytes = std::io::Cursor::new(Vec::new());
    let mut writer = WavWriter::new(&mut bytes, spec).unwrap();
    for &sample in samples {
        writer.write_sample(sample).unwrap();
    }
    writer.finalize().unwrap();
    bytes.into_inner()
}

pub fn flac(samples: &[f32], channels: usize, rate: u32) -> Vec<u8> {
    let samples: Vec<i32> = to_i16(samples).into_iter().map(i32::from).collect();
    let config = flacenc::config::Encoder::default().into_verified().unwrap();
    let source = flacenc::source::MemSource::from_samples(&samples, channels, 16, rate as usize);
    let mut stream =
        flacenc::encode_with_fixed_block_size(&config, source, config.block_size).unwrap();
    // The format does not count a short last block as the smallest one, but the
    // encoder does, which makes the file look like one with varying blocks.
    let block_size = config.block_size;
    stream
        .stream_info_mut()
        .set_block_sizes(block_size, block_size)
        .unwrap();
    let mut sink = flacenc::bitsink::ByteSink::new();
    stream.write(&mut sink).unwrap();
    sink.as_slice().to_vec()
}

pub fn mp3(samples: &[f32], rate: u32) -> Vec<u8> {
    mp3_at(samples, rate, 192)
}

/// MP3 at a bit rate in kbit/s. The encoder states no length, so several of
/// these joined together are one file with a variable bit rate.
pub fn mp3_at(samples: &[f32], rate: u32, bitrate: u32) -> Vec<u8> {
    let config = Mp3EncoderConfig {
        sample_rate: rate,
        bitrate,
        channels: 2,
        stereo_mode: StereoMode::Stereo,
        copyright: false,
        original: true,
    };
    encode_pcm_to_mp3(config, &to_i16(samples)).unwrap()
}

pub fn ogg(samples: &[f32], rate: u32) -> Vec<u8> {
    let left: Vec<f32> = samples.iter().step_by(2).copied().collect();
    let right: Vec<f32> = samples.iter().skip(1).step_by(2).copied().collect();
    let rate = NonZeroU32::new(rate).unwrap();
    let mut encoder = vorbis_enc::EncoderBuilder::new(rate, NonZeroU8::new(2).unwrap(), Vec::new())
        .build()
        .unwrap();
    encoder.encode_audio_block([&left[..], &right[..]]).unwrap();
    encoder.finish().unwrap()
}

/// Raw AAC packets and the configuration that describes them.
fn aac_packets(samples: &[f32], rate: u32) -> (Vec<Vec<u8>>, Vec<u8>) {
    let mut encoder = AacEncoder::new(rate, 2, 192_000).unwrap();
    let mut packets = encoder.encode_interleaved_f32(samples).unwrap();
    packets.extend(encoder.flush().unwrap());
    let config = encoder.audio_specific_config();
    (packets.into_iter().map(|p| p.data).collect(), config)
}

/// AAC as a bare stream: every packet gets a seven-byte ADTS header.
pub fn aac(samples: &[f32], rate: u32) -> Vec<u8> {
    let (packets, config) = aac_packets(samples, rate);
    let rate_index = (config[0] & 0b111) << 1 | config[1] >> 7;
    let mut out = Vec::new();
    for packet in packets {
        let length = packet.len() + 7;
        out.extend([
            0xff,
            0xf1,
            0b0100_0000 | rate_index << 2,
            0b1000_0000 | (length >> 11) as u8,
            (length >> 3) as u8,
            (length << 5) as u8 | 0b1_1111,
            0b1111_1100,
        ]);
        out.extend(packet);
    }
    out
}

/// AAC in the smallest MP4 file that is complete: one track, one chunk.
/// `timescale` is the number of timestamp ticks per second.
pub fn m4a(samples: &[f32], rate: u32, timescale: u32) -> Vec<u8> {
    let (packets, config) = aac_packets(samples, rate);
    let count = packets.len() as u32;
    let ticks = 1_024 * timescale / rate;

    let descriptor = |tag: u8, body: &[u8]| [&[tag, body.len() as u8], body].concat();
    let decoder_config = [&[0x40, 0x15, 0, 0, 0][..], &[0; 8], &descriptor(5, &config)].concat();
    let es = [
        &[0, 1, 0][..],
        &descriptor(4, &decoder_config),
        &descriptor(6, &[2]),
    ]
    .concat();
    let esds = atom(b"esds", &[&[0; 4][..], &descriptor(3, &es)].concat());
    let mp4a = atom(
        b"mp4a",
        &[
            &words16(&[0, 0, 0, 1, 0, 0, 0, 0, 2, 16, 0, 0, rate as u16, 0])[..],
            &esds,
        ]
        .concat(),
    );
    let sizes: Vec<u32> = packets.iter().map(|p| p.len() as u32).collect();

    let ftyp = atom(b"ftyp", b"M4A \0\0\0\0M4A isom");
    let moov = |chunk_offset: u32| {
        let stbl = [
            atom(b"stsd", &[&words(&[0, 1])[..], &mp4a].concat()),
            atom(b"stts", &words(&[0, 1, count, ticks])),
            atom(b"stsc", &words(&[0, 1, 1, count, 1])),
            atom(b"stsz", &[words(&[0, 0, count]), words(&sizes)].concat()),
            atom(b"stco", &words(&[0, 1, chunk_offset])),
        ]
        .concat();
        let dref = atom(
            b"dref",
            &[words(&[0, 1]), atom(b"url ", &words(&[1]))].concat(),
        );
        let minf = [
            atom(b"smhd", &words(&[0, 0])),
            atom(b"dinf", &dref),
            atom(b"stbl", &stbl),
        ]
        .concat();
        let mdia = [
            atom(
                b"mdhd",
                &words(&[0, 0, 0, timescale, count * ticks, 0x55c4_0000]),
            ),
            atom(b"hdlr", &[&words(&[0, 0])[..], b"soun", &[0; 13]].concat()),
            atom(b"minf", &minf),
        ]
        .concat();
        let mut tkhd = vec![0; 21];
        (tkhd[0], tkhd[3], tkhd[5]) = (3, 1, count * ticks);
        let trak = [atom(b"tkhd", &words(&tkhd)), atom(b"mdia", &mdia)].concat();
        let mut mvhd = vec![0; 25];
        (mvhd[3], mvhd[4], mvhd[24]) = (timescale, count * ticks, 2);
        atom(
            b"moov",
            &[atom(b"mvhd", &words(&mvhd)), atom(b"trak", &trak)].concat(),
        )
    };
    let data_start = ftyp.len() + moov(0).len() + 8;
    [
        ftyp,
        moov(data_start as u32),
        atom(b"mdat", &packets.concat()),
    ]
    .concat()
}

/// 16-bit samples in a Matroska file, with a cluster and an index entry
/// every two seconds, and timestamps in milliseconds.
pub fn mka(samples: &[f32], rate: u32) -> Vec<u8> {
    let track = [
        element(&[0xd7], &[1]),
        element(&[0x73, 0xc5], &[1]),
        element(&[0x83], &[2]),
        element(&[0x86], b"A_PCM/INT/LIT"),
        element(
            &[0xe1],
            &[
                element(&[0xb5], &f64::from(rate).to_be_bytes()),
                element(&[0x9f], &[2]),
                element(&[0x62, 0x64], &[16]),
            ]
            .concat(),
        ),
    ]
    .concat();
    let info = [
        element(&[0x2a, 0xd7, 0xb1], &1_000_000u32.to_be_bytes()),
        element(&[0x4d, 0x80], b"test"),
        element(&[0x57, 0x41], b"test"),
    ]
    .concat();
    let samples = to_i16(samples);
    let packet = rate as usize / 50 * 2;
    let clusters: Vec<Vec<u8>> = samples
        .chunks(packet * 100)
        .enumerate()
        .map(|(index, cluster)| {
            let mut body = element(&[0xe7], &(index as u32 * 2_000).to_be_bytes());
            for (index, packet) in cluster.chunks(packet).enumerate() {
                let mut block = vec![0x81];
                block.extend((index as u16 * 20).to_be_bytes());
                block.push(0x80);
                block.extend(packet.iter().flat_map(|sample| sample.to_le_bytes()));
                body.extend(element(&[0xa3], &block));
            }
            element(&[0x1f, 0x43, 0xb6, 0x75], &body)
        })
        .collect();
    let head = [
        element(&[0x15, 0x49, 0xa9, 0x66], &info),
        element(&[0x16, 0x54, 0xae, 0x6b], &element(&[0xae], &track)),
    ]
    .concat();
    let index = |first: usize| {
        let points = (0..clusters.len()).map(|n| {
            let offset = first + clusters[..n].iter().map(Vec::len).sum::<usize>();
            let place = [
                element(&[0xf7], &[1]),
                element(&[0xf1], &(offset as u64).to_be_bytes()),
                // The first block comes after the time of the cluster.
                element(&[0xf0], &13u64.to_be_bytes()),
            ]
            .concat();
            let time = element(&[0xb3], &(n as u32 * 2_000).to_be_bytes());
            element(&[0xbb], &[time, element(&[0xb7], &place)].concat())
        });
        element(
            &[0x1c, 0x53, 0xbb, 0x6b],
            &points.collect::<Vec<_>>().concat(),
        )
    };
    let first = head.len() + index(0).len();
    let segment = [head, index(first), clusters.concat()].concat();
    let header = element(&[0x42, 0x82], b"matroska");
    [
        element(&[0x1a, 0x45, 0xdf, 0xa3], &header),
        element(&[0x18, 0x53, 0x80, 0x67], &segment),
    ]
    .concat()
}

/// An element of a Matroska file, with its length in eight bytes.
fn element(id: &[u8], body: &[u8]) -> Vec<u8> {
    let length = (1u64 << 56 | body.len() as u64).to_be_bytes();
    [id, &length, body].concat()
}

fn atom(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
    [&(body.len() as u32 + 8).to_be_bytes()[..], name, body].concat()
}

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

fn words16(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}
