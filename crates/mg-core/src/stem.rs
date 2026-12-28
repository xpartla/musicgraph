use std::fmt;

use serde::{Deserialize, Serialize};

/// Identifies one lane of audio: the full mix or a separated instrument.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StemId {
    /// The original recording.
    Mix,
    /// Singing and speech.
    Vocals,
    /// The whole drum kit.
    Drums,
    /// Bass guitar or synth bass.
    Bass,
    /// All guitars together.
    Guitar,
    /// Piano and similar keys.
    Piano,
    /// Whatever the other stems do not hold.
    Other,
}

impl StemId {
    /// Lower-case name, as used in cache file names and in JSON.
    pub fn name(self) -> &'static str {
        match self {
            Self::Mix => "mix",
            Self::Vocals => "vocals",
            Self::Drums => "drums",
            Self::Bass => "bass",
            Self::Guitar => "guitar",
            Self::Piano => "piano",
            Self::Other => "other",
        }
    }
}

impl fmt::Display for StemId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_and_display_use_the_cache_file_name() {
        for (id, name) in [
            (StemId::Mix, "mix"),
            (StemId::Vocals, "vocals"),
            (StemId::Drums, "drums"),
            (StemId::Bass, "bass"),
            (StemId::Guitar, "guitar"),
            (StemId::Piano, "piano"),
            (StemId::Other, "other"),
        ] {
            let json = serde_json::to_string(&id).unwrap();
            assert_eq!(json, format!("\"{name}\""));
            assert_eq!(serde_json::from_str::<StemId>(&json).unwrap(), id);
            assert_eq!(id.to_string(), name);
        }
    }
}
