//! The model files on the disk: which ones RYM can download, and which ones it may delete.

use std::fs::{self, File};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde::Serialize;

use super::Purpose;
use crate::download::{self, Identity, Remote};

/// A model that RYM can download.
pub struct Entry {
    pub purpose: Purpose,
    pub title: &'static str,
    /// Who trained it.
    pub maker: &'static str,
    pub english_only: bool,
    /// `None` if there is nothing to compare it with.
    pub rating: Option<Rating>,
    /// Inside the folder for models. Everything but the default speech model, which the command-line
    /// tool shares, goes to `downloads`, away from the files of the user.
    pub file: &'static str,
    /// What Settings shows as the source of the download.
    pub page: &'static str,
    pub remote: Remote,
}

/// From 1 to 5, among the models of the same purpose.
#[derive(Clone, Copy, Serialize)]
pub struct Rating {
    pub speed: u8,
    pub accuracy: u8,
}

/// The first model of a purpose is the one that RYM recommends.
///
/// Sizes and SHA-256 are the publisher's, at the commit in the URL, so the file behind it stays the
/// same. See `https://huggingface.co/api/models/<page>/tree/main`.
pub const CATALOG: &[Entry] = &[
    Entry {
        purpose: Purpose::Speech,
        title: "Whisper large-v3-turbo",
        maker: "OpenAI",
        english_only: false,
        rating: Some(Rating {
            speed: 3,
            accuracy: 4,
        }),
        file: "ggml-large-v3-turbo-q5_0.bin",
        page: "huggingface.co/ggerganov/whisper.cpp",
        remote: Remote {
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-turbo-q5_0.bin",
            size: 574_041_195,
            sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
        },
    },
    Entry {
        purpose: Purpose::Speech,
        title: "Whisper large-v3",
        maker: "OpenAI",
        english_only: false,
        rating: Some(Rating {
            speed: 2,
            accuracy: 5,
        }),
        file: "downloads/ggml-large-v3-q5_0.bin",
        page: "huggingface.co/ggerganov/whisper.cpp",
        remote: Remote {
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-q5_0.bin",
            size: 1_081_140_203,
            sha256: "d75795ecff3f83b5faa89d1900604ad8c780abd5739fae406de19f23ecd98ad1",
        },
    },
    Entry {
        purpose: Purpose::Speech,
        title: "Whisper large-v2",
        maker: "OpenAI",
        english_only: false,
        rating: Some(Rating {
            speed: 2,
            accuracy: 4,
        }),
        file: "downloads/ggml-large-v2-q5_0.bin",
        page: "huggingface.co/ggerganov/whisper.cpp",
        remote: Remote {
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v2-q5_0.bin",
            size: 1_080_732_091,
            sha256: "3a214837221e4530dbc1fe8d734f302af393eb30bd0ed046042ebf4baf70f6f2",
        },
    },
    Entry {
        purpose: Purpose::Speech,
        title: "Whisper medium",
        maker: "OpenAI",
        english_only: false,
        rating: Some(Rating {
            speed: 3,
            accuracy: 3,
        }),
        file: "downloads/ggml-medium-q5_0.bin",
        page: "huggingface.co/ggerganov/whisper.cpp",
        remote: Remote {
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-medium-q5_0.bin",
            size: 539_212_467,
            sha256: "19fea4b380c3a618ec4723c3eef2eb785ffba0d0538cf43f8f235e7b3b34220f",
        },
    },
    Entry {
        purpose: Purpose::Speech,
        title: "Whisper medium.en",
        maker: "OpenAI",
        english_only: true,
        rating: Some(Rating {
            speed: 3,
            accuracy: 4,
        }),
        file: "downloads/ggml-medium.en-q5_0.bin",
        page: "huggingface.co/ggerganov/whisper.cpp",
        remote: Remote {
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-medium.en-q5_0.bin",
            size: 539_225_533,
            sha256: "76733e26ad8fe1c7a5bf7531a9d41917b2adc0f20f2e4f5531688a8c6cd88eb0",
        },
    },
    Entry {
        purpose: Purpose::Speech,
        title: "Whisper small",
        maker: "OpenAI",
        english_only: false,
        rating: Some(Rating {
            speed: 4,
            accuracy: 3,
        }),
        file: "downloads/ggml-small.bin",
        page: "huggingface.co/ggerganov/whisper.cpp",
        remote: Remote {
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-small.bin",
            size: 487_601_967,
            sha256: "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b",
        },
    },
    Entry {
        purpose: Purpose::Speech,
        title: "Whisper small.en",
        maker: "OpenAI",
        english_only: true,
        rating: Some(Rating {
            speed: 4,
            accuracy: 3,
        }),
        file: "downloads/ggml-small.en.bin",
        page: "huggingface.co/ggerganov/whisper.cpp",
        remote: Remote {
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-small.en.bin",
            size: 487_614_201,
            sha256: "c6138d6d58ecc8322097e0f987c32f1be8bb0a18532a3f88f734d1bbf9c41e5d",
        },
    },
    Entry {
        purpose: Purpose::Speech,
        title: "Whisper base",
        maker: "OpenAI",
        english_only: false,
        rating: Some(Rating {
            speed: 5,
            accuracy: 2,
        }),
        file: "downloads/ggml-base.bin",
        page: "huggingface.co/ggerganov/whisper.cpp",
        remote: Remote {
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-base.bin",
            size: 147_951_465,
            sha256: "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe",
        },
    },
    Entry {
        purpose: Purpose::Speech,
        title: "Whisper base.en",
        maker: "OpenAI",
        english_only: true,
        rating: Some(Rating {
            speed: 5,
            accuracy: 2,
        }),
        file: "downloads/ggml-base.en.bin",
        page: "huggingface.co/ggerganov/whisper.cpp",
        remote: Remote {
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-base.en.bin",
            size: 147_964_211,
            sha256: "a03779c86df3323075f5e796cb2ce5029f00ec8869eee3fdfb897afe36c6d002",
        },
    },
    Entry {
        purpose: Purpose::Speech,
        title: "Whisper tiny",
        maker: "OpenAI",
        english_only: false,
        rating: Some(Rating {
            speed: 5,
            accuracy: 1,
        }),
        file: "downloads/ggml-tiny.bin",
        page: "huggingface.co/ggerganov/whisper.cpp",
        remote: Remote {
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-tiny.bin",
            size: 77_691_713,
            sha256: "be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21",
        },
    },
    Entry {
        purpose: Purpose::Speech,
        title: "Whisper tiny.en",
        maker: "OpenAI",
        english_only: true,
        rating: Some(Rating {
            speed: 5,
            accuracy: 1,
        }),
        file: "downloads/ggml-tiny.en.bin",
        page: "huggingface.co/ggerganov/whisper.cpp",
        remote: Remote {
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-tiny.en.bin",
            size: 77_704_715,
            sha256: "921e4cf8686fdd993dcd081a5da5b6c365bfde1162e72b08d75ac75289920b1f",
        },
    },
    Entry {
        purpose: Purpose::Formatting,
        title: "Gemma 4 E2B",
        maker: "Google",
        english_only: false,
        rating: Some(Rating {
            speed: 3,
            accuracy: 5,
        }),
        file: "downloads/gemma-4-E2B_q4_0-it.gguf",
        page: "huggingface.co/google/gemma-4-E2B-it-qat-q4_0-gguf",
        remote: Remote {
            url: "https://huggingface.co/google/gemma-4-E2B-it-qat-q4_0-gguf/resolve/675cff42a74c774d6cb76f76d8eacb49b48c9b93/gemma-4-E2B_q4_0-it.gguf",
            size: 3_349_516_256,
            sha256: "fa401b55b07ee70a54c6dae3903c783a6e65064312529ea57175cb5f8dec6634",
        },
    },
    Entry {
        purpose: Purpose::Formatting,
        title: "Qwen3.5 2B",
        maker: "Alibaba",
        english_only: false,
        rating: Some(Rating {
            speed: 4,
            accuracy: 3,
        }),
        file: "downloads/Qwen_Qwen3.5-2B-Q4_K_M.gguf",
        page: "huggingface.co/bartowski/Qwen_Qwen3.5-2B-GGUF",
        remote: Remote {
            url: "https://huggingface.co/bartowski/Qwen_Qwen3.5-2B-GGUF/resolve/7d26695454df6de5fbcce2e58681e62dae06ce43/Qwen_Qwen3.5-2B-Q4_K_M.gguf",
            size: 1_396_198_496,
            sha256: "57a1085840f497d764a7fc5d346922dbde961efb54cc792ea81d694fd846a1d8",
        },
    },
    Entry {
        purpose: Purpose::Formatting,
        title: "Granite 4.2 3B",
        maker: "IBM",
        english_only: false,
        rating: Some(Rating {
            speed: 3,
            accuracy: 3,
        }),
        file: "downloads/granite-4.2-3b-Q4_K_M.gguf",
        page: "huggingface.co/ibm-granite/granite-4.2-3b-GGUF",
        remote: Remote {
            url: "https://huggingface.co/ibm-granite/granite-4.2-3b-GGUF/resolve/c40945d71cd90f249a56985e8155551a9188dc30/granite-4.2-3b-Q4_K_M.gguf",
            size: 2_244_011_552,
            sha256: "e0406663965846ae22a403456eb826ccce5f450840491f71952f18a7cb78e7d5",
        },
    },
    Entry {
        purpose: Purpose::Formatting,
        title: "Ministral 3 8B",
        maker: "Mistral",
        english_only: false,
        rating: Some(Rating {
            speed: 1,
            accuracy: 4,
        }),
        file: "downloads/Ministral-3-8B-Instruct-2512-Q4_K_M.gguf",
        page: "huggingface.co/mistralai/Ministral-3-8B-Instruct-2512-GGUF",
        remote: Remote {
            url: "https://huggingface.co/mistralai/Ministral-3-8B-Instruct-2512-GGUF/resolve/0102285ad796bd99af90f58de616092e5630e970/Ministral-3-8B-Instruct-2512-Q4_K_M.gguf",
            size: 5_198_911_904,
            sha256: "33e7a72cf5e6e2cfc2f2847075acc013d68bba023e35310cef86b5cf8fdca761",
        },
    },
    Entry {
        purpose: Purpose::Formatting,
        title: "Llama 3.2 3B",
        maker: "Meta",
        english_only: false,
        rating: Some(Rating {
            speed: 3,
            accuracy: 2,
        }),
        file: "downloads/Llama-3.2-3B-Instruct-Q4_K_M.gguf",
        page: "huggingface.co/bartowski/Llama-3.2-3B-Instruct-GGUF",
        remote: Remote {
            url: "https://huggingface.co/bartowski/Llama-3.2-3B-Instruct-GGUF/resolve/5ab33fa94d1d04e903623ae72c95d1696f09f9e8/Llama-3.2-3B-Instruct-Q4_K_M.gguf",
            size: 2_019_377_696,
            sha256: "6c1a2b41161032677be168d354123594c0e6e67d2b9227c84f296ad037c728ff",
        },
    },
    Entry {
        purpose: Purpose::Formatting,
        title: "Llama 3 8B",
        maker: "Meta",
        english_only: false,
        rating: Some(Rating {
            speed: 1,
            accuracy: 2,
        }),
        file: "downloads/Meta-Llama-3-8B-Instruct-Q4_K_M.gguf",
        page: "huggingface.co/bartowski/Meta-Llama-3-8B-Instruct-GGUF",
        remote: Remote {
            url: "https://huggingface.co/bartowski/Meta-Llama-3-8B-Instruct-GGUF/resolve/4ebc4aa83d60a5d6f9e1e1e9272a4d6306d770c1/Meta-Llama-3-8B-Instruct-Q4_K_M.gguf",
            size: 4_920_734_272,
            sha256: "8ba9baf3a7345f705a11878397500fb25174034f0fd784e83aa4a96aaa47735f",
        },
    },
    Entry {
        purpose: Purpose::Speakers,
        title: "Nemotron 3 Diarization",
        maker: "NVIDIA",
        english_only: false,
        rating: None,
        file: "downloads/Nemotron-3-Diarization.q8_0.gguf",
        page: "huggingface.co/nvidia/Nemotron-3-Diarization",
        remote: Remote {
            url: "https://huggingface.co/nvidia/Nemotron-3-Diarization/resolve/52a432672732425e4c19765b9fec9b5810e6f4ba/Nemotron-3-Diarization.q8_0.gguf",
            size: 107_012_128,
            sha256: "08456d9e22cd9a323c0364d98375f3746d6e68507ebb705cd46438c534c7a3a1",
        },
    },
];

/// A file that RYM downloaded, with the right content, so it can be downloaded again.
pub struct Verified<'a> {
    entry: &'a Entry,
    file: Identity,
}

/// The folder for models, and what RYM can download into it.
#[derive(Clone)]
pub struct Files {
    folder: PathBuf,
    catalog: &'static [Entry],
}

impl Files {
    pub fn new(folder: PathBuf, catalog: &'static [Entry]) -> Self {
        Self { folder, catalog }
    }

    pub fn path(&self, entry: &Entry) -> PathBuf {
        self.folder.join(entry.file)
    }

    pub fn entries(&self, purpose: Purpose) -> impl Iterator<Item = &'static Entry> {
        let entries = self.catalog.iter();
        entries.filter(move |entry| entry.purpose == purpose)
    }

    /// The model that RYM downloads to this path.
    pub fn entry(&self, path: &Path) -> Option<&'static Entry> {
        self.catalog.iter().find(|entry| self.path(entry) == path)
    }

    /// Whether RYM downloaded the file. Any other one is the user's, also a copy of the same model.
    pub fn is_download(&self, entry: &Entry) -> bool {
        entry.remote.is_at(&self.path(entry))
    }

    /// Reads the whole file to make sure that it is still the download, because another program can have
    /// written to it.
    pub fn verify<'a>(&self, entry: &'a Entry) -> Result<Verified<'a>> {
        let mut file = File::open(self.path(entry)).context("cannot read the file")?;
        let identity = Identity::new(&file.metadata()?);
        ensure!(
            self.is_download(entry) && entry.remote.is_in(&mut file)?,
            "The file is not the one that RYM downloaded, so RYM does not delete it."
        );
        Ok(Verified {
            entry,
            file: identity,
        })
    }

    /// Nothing else in RYM deletes a model.
    pub fn delete(&self, Verified { entry, file }: Verified) -> Result<()> {
        let path = self.path(entry);
        ensure!(
            self.is_download(entry) && Identity::new(&path.symlink_metadata()?) == file,
            "The file has just changed, so RYM does not delete it."
        );
        fs::remove_file(path).context("cannot delete the file")
    }

    /// Removes what downloads left behind if RYM ended during them. Not while one runs.
    pub fn clean_up(&self) {
        for entry in self.catalog {
            download::clean_up(&self.path(entry));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use rym::transcribe;

    use super::*;
    use crate::download::tests::pretend_download;

    const SPEECH: Entry = Entry {
        purpose: Purpose::Speech,
        title: "Fake",
        maker: "Nobody",
        english_only: false,
        rating: None,
        file: "fake.bin",
        page: "example.com",
        remote: Remote {
            url: "http://127.0.0.1/fake.bin",
            size: 4,
            sha256: "a18b869b2e81c0c529552a3c4fa5c92ed08b98a4e146aed778d71d27517f83ac",
        },
    };
    const FAKES: &[Entry] = &[SPEECH];

    /// An empty folder for models, inside one for the user's own files.
    fn folder(name: &str) -> (PathBuf, Files) {
        let own = std::env::temp_dir().join(format!("rym-files-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&own);
        fs::create_dir_all(own.join("models")).unwrap();
        (own.clone(), Files::new(own.join("models"), FAKES))
    }

    #[test]
    fn deletes_only_what_it_downloaded() {
        let (own, files) = folder("delete");
        let path = files.path(&SPEECH);
        let neighbour = own.join("models/mine.bin");
        fs::write(&neighbour, "mine").unwrap();
        let download = || {
            fs::write(&path, "full").unwrap();
            pretend_download(&path, SPEECH.remote);
        };
        download();
        files.delete(files.verify(&SPEECH).unwrap()).unwrap();
        assert!(!path.exists());
        assert!(files.verify(&SPEECH).is_err(), "it is gone");

        // A file of the user under the same name, also with the same size or the same content.
        for own in ["another model", "mine", "full"] {
            fs::write(&path, own).unwrap();
            assert!(!files.is_download(&SPEECH));
            assert!(files.verify(&SPEECH).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), own);
        }

        // The user replaces the download, or writes to it, while RYM reads it or after that.
        let mine = own.join("models/new.bin");
        let replace: [&dyn Fn(); 3] = [
            &|| fs::write(&path, "mine").unwrap(),
            &|| {
                fs::write(&mine, "mine").unwrap();
                fs::rename(&mine, &path).unwrap();
            },
            &|| {
                fs::write(&mine, "mine").unwrap();
                pretend_download(&mine, SPEECH.remote);
                fs::rename(&mine, &path).unwrap();
            },
        ];
        for replace in replace {
            download();
            let verified = files.verify(&SPEECH).unwrap();
            replace();
            assert!(files.delete(verified).is_err());
            assert!(files.verify(&SPEECH).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), "mine");
        }
        fs::remove_file(&path).unwrap();

        // A link to a file of the user, even to a download.
        let target = own.join("target.bin");
        fs::write(&target, "full").unwrap();
        pretend_download(&target, SPEECH.remote);
        symlink(&target, &path).unwrap();
        assert!(files.verify(&SPEECH).is_err());
        assert!(path.is_symlink());
        assert_eq!(fs::read_to_string(&target).unwrap(), "full");
        assert_eq!(fs::read_to_string(&neighbour).unwrap(), "mine");
        assert!(files.entry(&neighbour).is_none());
        fs::remove_dir_all(own).unwrap();
    }

    #[test]
    fn the_catalog_matches_the_urls_and_has_the_default_model() {
        let default = transcribe::default_model().unwrap();
        let files = Files::new(default.parent().unwrap().into(), CATALOG);
        let entry = files.entry(&default).unwrap();
        assert!(entry.purpose == Purpose::Speech);
        let first = files.entries(Purpose::Speech).next().unwrap();
        assert!(files.path(first) == default, "the recommended one");
        for entry in CATALOG {
            let same = |other: &&Entry| other.file == entry.file || other.title == entry.title;
            assert_eq!(CATALOG.iter().filter(same).count(), 1);
            let name = entry.file.rsplit('/').next().unwrap();
            assert!(entry.remote.url.ends_with(&format!("/{name}")));
            let page = format!("https://{}/resolve/", entry.page);
            assert!(entry.remote.url.starts_with(&page));
        }
    }
}
