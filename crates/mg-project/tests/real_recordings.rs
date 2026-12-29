//! What must be true of any real recording. Run by `scripts/test-real.sh`.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use mg_core::testing::real_recordings;
use mg_project::{Cache, FakeSeparator, Request, StemSource, load};

/// Name and contents of every file in a folder.
fn contents(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap())
        .map(|entry| {
            let name = entry.file_name().into_string().unwrap();
            (name, fs::read(entry.path()).unwrap())
        })
        .collect()
}

#[test]
#[ignore = "needs MUSICGRAPH_ASSETS"]
fn real_recordings_give_the_same_project_twice() {
    let recordings = real_recordings();
    assert!(!recordings.is_empty());
    for path in recordings {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let run = || {
            let dir = tempfile::tempdir().unwrap();
            let request = Request {
                source: &path,
                range: Some((60.0, 80.0)),
                stems: StemSource::Model {
                    separator: &FakeSeparator,
                    id: FakeSeparator::MODEL_ID,
                },
                mix: None,
            };
            let outcome = Cache::at(dir.path()).run(&request, &mut |_| {}).unwrap();
            assert_eq!((outcome.ran.len(), outcome.failed.len()), (6, 0), "{name}");
            let project = load(&outcome.dir).unwrap();
            assert_eq!(project.stems.len(), 6, "{name}");
            for (id, stem) in &project.stems {
                assert_eq!(stem.frames(), 20 * 44_100, "{name}: {id}");
                let peak = stem.samples.iter().fold(0.0f32, |max, s| max.max(s.abs()));
                assert!(peak > 0.0, "{name}: {id} is silent");
            }
            ["analysis", "stems"].map(|folder| contents(&outcome.dir.join(folder)))
        };
        let first = run();
        assert_eq!((first[0].len(), first[1].len()), (6, 6), "{name}");
        // Not `assert_eq`, which would print megabytes.
        assert!(first == run(), "{name}: the second run differs");
    }
}
