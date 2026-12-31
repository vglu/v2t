//! Card 151: which file the player gets. Paths are planted in the store the way
//! a job or an import leaves them.

use super::*;
use crate::record_store::{MadeBy, NewRecord, SourceKindOfRecord, VoicesFrom};
use crate::test_files::{link_file, link_folder, on_disk};
use crate::transcript_cleanup::{RecordCue, RecordCues};
use std::cell::RefCell;
use std::fs;

struct Env {
    dir: tempfile::TempDir,
    store: RecordStore,
    allowed: RefCell<Vec<PathBuf>>,
}

impl Env {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store =
            RecordStore::open(&dir.path().join("data"), &dir.path().join("local")).unwrap();
        // A folder with Cyrillic letters and spaces, as user folders have.
        fs::create_dir(dir.path().join("Мои записи")).unwrap();
        Env {
            dir,
            store,
            allowed: RefCell::default(),
        }
    }

    fn file(&self, name: &str) -> PathBuf {
        let path = self.dir.path().join("Мои записи").join(name);
        fs::write(&path, name.as_bytes()).unwrap();
        path
    }

    fn record(&self, media: Option<PathBuf>, kept_video: Option<PathBuf>) -> String {
        let txt = self.dir.path().join(format!("{}.txt", uuid::Uuid::new_v4()));
        fs::write(&txt, "Hello.").unwrap();
        self.store
            .create_from_job(NewRecord {
                queue_item_id: "row-1".to_string(),
                track: 1,
                title: "Meeting".to_string(),
                source_kind: SourceKindOfRecord::Local,
                source: "meeting".to_string(),
                media_path: media,
                kept_video,
                txt,
                language: None,
                made_by: MadeBy::Local,
                voices_from: VoicesFrom::Source,
                duration_ms: Some(1_000),
                engine: None,
                model: None,
                provenance_json: None,
                cues: RecordCues {
                    cues: vec![RecordCue::Speech {
                        start_ms: 0,
                        end_ms: 900,
                        text: "Hello.".to_string(),
                        speaker: None,
                    }],
                },
                words: Vec::new(),
                collapsed: Vec::new(),
                sound: None,
            })
            .unwrap()
    }

    /// The saved audio copy, attached as a job does it.
    fn keep_audio(&self, id: &str) {
        let made = self.file("made.m4a");
        self.store.attach_audio(id, &made).unwrap();
    }

    fn open(&self, id: &str, sound_only: bool) -> Result<MediaAccess, String> {
        let results = self.dir.path().join("Мои записи");
        self.open_with(id, sound_only, results.to_str())
    }

    fn open_with(&self, id: &str, sound_only: bool, results: Option<&str>) -> Result<MediaAccess, String> {
        self.allowed.borrow_mut().clear();
        open(&self.store, id, sound_only, results, &|path| {
            self.allowed.borrow_mut().push(path.to_path_buf());
            Ok(())
        })
    }

    /// What was opened: kind, origin and file name; only that file was allowed.
    fn opened(&self, id: &str) -> (&'static str, &'static str, String) {
        let access = self.open(id, false).expect("something to play");
        assert_eq!(self.allowed.borrow().as_slice(), [PathBuf::from(&access.path)]);
        assert!(!access.path.starts_with(r"\\?\"), "{}", access.path);
        let name = Path::new(&access.path).file_name().unwrap();
        (access.kind, access.from, name.to_string_lossy().into_owned())
    }

    fn refused(&self, id: &str) {
        let error = self.open(id, false).expect_err("nothing to play");
        assert!(error.starts_with("record-no-media"), "{error}");
        assert!(self.allowed.borrow().is_empty());
    }
}

#[test]
fn an_original_video_is_played_where_it_lies_and_before_the_copy() {
    let env = Env::new();
    let video = env.file("созвон.mp4");
    let id = env.record(Some(video.clone()), None);
    env.keep_audio(&id);

    assert_eq!(env.opened(&id), ("video", "original", "созвон.mp4".into()));

    // Another file under the same name is not the one that was recognised.
    fs::write(&video, b"something else entirely").unwrap();
    assert_eq!(env.opened(&id), ("audio", "copy", "audio.m4a".into()));
}

#[test]
fn the_kept_video_of_a_link_is_played() {
    let env = Env::new();
    let id = env.record(None, Some(env.file("talk.webm")));
    env.keep_audio(&id);
    assert_eq!(env.opened(&id), ("video", "keptVideo", "talk.webm".into()));
}

/// The window seeks in a VBR MP3 by estimate, seconds off in a long file: the
/// saved copy is played instead wherever the record has one.
#[test]
fn an_original_of_sound_stands_behind_the_saved_copy() {
    let env = Env::new();
    let id = env.record(Some(env.file("голос.mp3")), None);
    assert_eq!(env.opened(&id), ("audio", "original", "голос.mp3".into()));
    env.keep_audio(&id);
    assert_eq!(env.opened(&id), ("audio", "copy", "audio.m4a".into()));
}

#[test]
fn a_video_the_window_cannot_play_gives_way_to_the_sound() {
    let env = Env::new();
    let id = env.record(Some(env.file("old.avi")), None);
    let error = env.open(&id, true).expect_err("no sound kept");
    assert!(error.starts_with("record-no-media"), "{error}");
    env.keep_audio(&id);
    assert_eq!(env.open(&id, true).unwrap().from, "copy");
}

#[test]
fn a_record_whose_media_is_a_document_opens_nothing() {
    let env = Env::new();
    for name in ["notes.txt", "scan.pdf", "keys.json"] {
        let planted = env.file(name);
        let id = env.record(Some(planted.clone()), Some(planted));
        env.refused(&id);
    }
}

#[test]
fn a_hard_link_and_a_missing_file_open_nothing() {
    let env = Env::new();
    let secret = env.file("secret.mp4");
    let door = env.dir.path().join("door.mp4");
    fs::hard_link(&secret, &door).unwrap();
    env.refused(&env.record(Some(door), None));

    let gone = env.file("gone.mp4");
    let id = env.record(Some(gone.clone()), None);
    fs::remove_file(gone).unwrap();
    // A file that is gone can be pointed at again (card 152).
    let error = env.open(&id, false).expect_err("gone");
    assert!(error.starts_with("record-original-missing"), "{error}");
}

/// Card 224: the folder of the original may be a link, the file itself may not. Size and
/// time tell that it is the file that was recognised.
#[test]
fn an_original_behind_a_linked_folder_is_played_and_a_linked_file_is_not() {
    let env = Env::new();
    let video = env.file("talk.mp4");
    let door = env.dir.path().join("door");
    link_folder(&door, video.parent().unwrap());
    let id = env.record(Some(door.join("talk.mp4")), None);
    assert_eq!(env.opened(&id), ("video", "original", "talk.mp4".into()));

    let link = env.dir.path().join("talk.mp4");
    if link_file(&link, &video) {
        env.refused(&env.record(Some(link), None));
    }

    // The link leads to another file of that name now.
    let private = env.dir.path().join("private");
    fs::create_dir(&private).unwrap();
    fs::write(private.join("talk.mp4"), b"something private").unwrap();
    fs::rename(&door, env.dir.path().join("old door")).unwrap();
    link_folder(&door, &private);
    assert!(env.open(&id, false).is_err());
    assert!(env.allowed.borrow().is_empty());
}

/// Card 224, review: a kept video has no size to know it by.
#[test]
fn a_kept_video_behind_a_link_is_played_only_from_the_results_folder() {
    let env = Env::new();
    let results = on_disk(env.dir.path()).join("Мои записи");
    let private = on_disk(env.dir.path()).join("private");
    fs::create_dir(&private).unwrap();
    fs::write(private.join("talk.mp4"), b"private").unwrap();
    env.file("talk.mp4");
    let way = env.dir.path().join("way");
    link_folder(&way, &results);
    link_folder(&results.join("inner"), &private);
    let door = env.dir.path().join("door");
    link_folder(&door, &results.join("inner"));

    // The results folder itself by a link to it.
    let kept = env.record(None, Some(way.join("talk.mp4")));
    for spelled in [&results, &way] {
        assert!(env.open_with(&kept, false, spelled.to_str()).is_ok(), "{spelled:?}");
    }
    // The folder was changed since, or is not set: refused, as before.
    for other in [private.to_str(), None] {
        assert!(env.open_with(&kept, false, other).is_err(), "{other:?}");
    }
    // Links that lead out of it.
    for folder in [results.join("inner"), way.join("inner"), door] {
        let out = env.record(None, Some(folder.join("talk.mp4")));
        for spelled in [results.to_str(), way.to_str(), None] {
            assert!(env.open_with(&out, false, spelled).is_err(), "{folder:?} {spelled:?}");
            assert!(env.allowed.borrow().is_empty());
            assert_eq!(env.store.frames_source(&out, spelled).unwrap(), None);
        }
    }
    // Without a link on its way it is played wherever it lies, as before.
    let plain = env.record(None, Some(private.join("talk.mp4")));
    assert!(env.open_with(&plain, false, results.to_str()).is_ok());
}

#[cfg(windows)]
#[test]
fn an_original_on_a_network_folder_is_not_opened() {
    let env = Env::new();
    // Planted as a kept video: its row needs no look at the disk.
    let id = env.record(None, Some(PathBuf::from(r"\\server\share\talk.mp4")));
    env.refused(&id);
    env.keep_audio(&id);
    assert_eq!(env.opened(&id).1, "copy");
}

#[test]
fn a_path_given_in_place_of_a_record_id_opens_nothing() {
    let env = Env::new();
    let video = env.file("free.mp4");
    let error = env
        .open(&video.to_string_lossy(), false)
        .expect_err("not a record");
    assert!(error.starts_with("record-not-found"), "{error}");
    assert!(env.allowed.borrow().is_empty());
}

/// The command takes a record and a choice, never a path.
#[test]
fn the_command_takes_no_path_from_the_window() {
    let lib = include_str!("lib.rs");
    let from = lib.find("async fn open_record_media(").expect("the command");
    let signature = &lib[from..from + lib[from..].find(") ->").expect("its result")];
    let asked: Vec<&str> = signature
        .lines()
        .skip(1)
        .filter_map(|line| line.trim().split_once(':').map(|(name, _)| name))
        .collect();
    assert_eq!(asked, ["app", "records", "record_id", "sound_only"]);
}
