//! Command-line arguments and loading of the song they name.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::Parser;
use mg_core::{AudioBuffer, Seconds};
use mg_io::parse_timecode;

/// A microscope for songs: plays an audio file and shows it in the terminal.
#[derive(Debug, Parser)]
#[command(version, arg_required_else_help = true)]
pub(crate) struct Cli {
    /// The song: FLAC, MP3, WAV, Ogg Vorbis or AAC
    pub(crate) file: PathBuf,

    /// Start here instead of at the beginning, for example 7:42
    #[arg(long, value_name = "TIME", value_parser = parse_timecode)]
    pub(crate) from: Option<Seconds>,

    /// Stop here instead of at the end
    #[arg(long, value_name = "TIME", value_parser = parse_timecode)]
    pub(crate) to: Option<Seconds>,

    /// Use the stems in this folder instead of separating the song: files named
    /// vocals, drums, bass, guitar, piano or other
    #[arg(long, value_name = "DIR")]
    pub(crate) stems: Option<PathBuf>,

    /// Run without a sound device, in silence
    #[arg(long)]
    pub(crate) no_audio: bool,

    /// Write everything that would have been heard, pauses included, to a WAV
    /// file on exit. It is kept in memory until then, about 1.3 GB an hour
    #[arg(long, value_name = "WAV", requires = "no_audio")]
    pub(crate) record_output: Option<PathBuf>,
}

impl Cli {
    /// Loads the requested part of the song.
    pub(crate) fn load(&self) -> Result<AudioBuffer> {
        match mg_io::decode::load(&self.file, self.range()) {
            // The library would name the end of the range, which nobody gave.
            Err(mg_io::Error::EmptyRange { .. }) if self.to.is_none() => {
                let from = self.from.unwrap_or(0.0);
                bail!("{} ends before {from} s", self.file.display())
            }
            loaded => Ok(loaded?),
        }
    }

    /// The requested part of the song in seconds, if it is not all of it.
    pub(crate) fn range(&self) -> Option<(Seconds, Seconds)> {
        let from = self.from.unwrap_or(0.0);
        let to = self.to.unwrap_or(f64::INFINITY);
        (self.from.is_some() || self.to.is_some()).then_some((from, to))
    }

    /// The song's name for the screen.
    pub(crate) fn song_name(&self) -> String {
        let name = self.file.file_name().unwrap_or(self.file.as_os_str());
        name.to_string_lossy().into_owned()
    }

    /// Fails now, and not after an hour of recording, if the output cannot be
    /// written or would replace the song itself.
    pub(crate) fn check_output(&self) -> Result<()> {
        let Some(output) = &self.record_output else {
            return Ok(());
        };
        if is_same_file(output, &self.file) {
            bail!("--record-output would overwrite the song itself");
        }
        // Appending leaves an earlier recording as it is.
        std::fs::File::options()
            .create(true)
            .append(true)
            .open(output)
            .with_context(|| format!("cannot write {}", output.display()))?;
        Ok(())
    }
}

fn is_same_file(a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

#[cfg(test)]
mod tests {
    use clap::error::ErrorKind;
    use mg_core::testsignal::sine;
    use mg_e2e::write_wav;

    use super::*;

    fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(std::iter::once("musicgraph").chain(args.iter().copied()))
    }

    #[test]
    fn reads_all_arguments() {
        let cli = parse(&[
            "a song.mp3",
            "--from",
            "7:42",
            "--to=1:00:01.5",
            "--stems",
            "my stems",
            "--no-audio",
            "--record-output",
            "out.wav",
        ])
        .unwrap();
        assert_eq!(cli.file, Path::new("a song.mp3"));
        assert_eq!((cli.from, cli.to), (Some(462.0), Some(3_601.5)));
        assert_eq!(cli.range(), Some((462.0, 3_601.5)));
        assert_eq!(cli.stems.as_deref(), Some(Path::new("my stems")));
        assert!(cli.no_audio);
        assert_eq!(cli.record_output.as_deref(), Some(Path::new("out.wav")));

        let plain = parse(&["dir/song.wav"]).unwrap();
        assert_eq!((plain.from, plain.to, plain.no_audio), (None, None, false));
        assert_eq!((plain.range(), plain.stems.as_deref()), (None, None));
        assert_eq!(plain.song_name(), "song.wav");
    }

    #[test]
    fn rejects_wrong_arguments() {
        for (args, kind) in [
            (&[][..], ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand),
            (&["--no-audio"], ErrorKind::MissingRequiredArgument),
            (&["a.wav", "--from", "soon"], ErrorKind::ValueValidation),
            (
                &["a.wav", "--record-output", "b.wav"],
                ErrorKind::MissingRequiredArgument,
            ),
            (&["a.wav", "b.wav"], ErrorKind::UnknownArgument),
        ] {
            assert_eq!(parse(args).unwrap_err().kind(), kind, "{args:?}");
        }
    }

    #[test]
    fn loads_the_range() {
        let dir = tempfile::tempdir().unwrap();
        let song = dir.path().join("song.wav");
        write_wav(&song, &sine(440.0, 0.5, 3.0), 1).unwrap();
        let load = |args: &[&str]| {
            let song = song.to_str().unwrap();
            parse(&[&[song], args].concat()).unwrap().load()
        };
        assert_eq!(load(&[]).unwrap().duration(), 3.0);
        assert_eq!(load(&["--from", "1"]).unwrap().duration(), 2.0);
        assert_eq!(load(&["--to", "1"]).unwrap().duration(), 1.0);
        assert_eq!(load(&["--from=1", "--to=1.5"]).unwrap().duration(), 0.5);

        let past_the_end = load(&["--from", "0:07"]).unwrap_err().to_string();
        assert!(past_the_end.ends_with("song.wav ends before 7 s"));
        let reversed = load(&["--from=2", "--to=1"]).unwrap_err().to_string();
        assert_eq!(reversed, "no audio between 2 s and 1 s");
    }

    #[test]
    fn the_output_must_be_writable_and_not_the_song() {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name).to_str().unwrap().to_owned();
        std::fs::write(path("song.wav"), "song").unwrap();
        std::fs::write(path("old.wav"), "old").unwrap();
        let check = |output: &str| {
            let output = path(output);
            let args = ["--no-audio", "--record-output", &output, &path("song.wav")];
            parse(&args).unwrap().check_output()
        };
        assert!(check("new.wav").is_ok());
        assert!(check("old.wav").is_ok());
        assert_eq!(std::fs::read(path("old.wav")).unwrap(), b"old");

        let same = check("./song.wav").unwrap_err().to_string();
        assert!(same.contains("overwrite the song"), "{same}");
        assert_eq!(std::fs::read(path("song.wav")).unwrap(), b"song");
        let missing = check("no/such/folder.wav").unwrap_err().to_string();
        assert!(missing.starts_with("cannot write"), "{missing}");
    }
}
