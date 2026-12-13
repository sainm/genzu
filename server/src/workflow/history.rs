//! An immutable, per-Run index for replay keys. The winning Event publishes
//! the only authoritative shard directory together with the new revision.
//! A concurrent loser can leave an unreferenced blob, never a published key.
use super::{Event, Repository, Result, Workflow, hash_input};
use crate::{Error, digest, hash_id, write_once};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::Path};

type Directory = BTreeMap<String, String>;
type Shard = BTreeMap<String, u64>;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct KeyIndex {
    directory: Directory,
    checksum: String,
}

fn checksum(view: &Workflow, directory: &Directory) -> Result<String> {
    hash_input(
        "workflow-keys-v1",
        &(&view.run_id, &view.snapshot_id, view.revision, directory),
    )
}

impl KeyIndex {
    fn shard(&self, dir: &Path, view: &Workflow, prefix: &str) -> Option<Shard> {
        if self.checksum != checksum(view, &self.directory).ok()? {
            return None;
        }
        let Some(hash) = self.directory.get(prefix) else {
            return Some(Shard::new());
        };
        hash_id(hash).ok()?;
        let bytes = fs::read(dir.join("key-index").join(hash)).ok()?;
        if digest(&bytes) != *hash {
            return None;
        }
        serde_json::from_slice(&bytes).ok()
    }
}

#[derive(Default)]
pub(super) struct PendingIndex {
    directory: Directory,
    changes: BTreeMap<String, Shard>,
}

impl PendingIndex {
    fn insert(&mut self, key: &str, revision: u64) {
        let hash = digest(key);
        self.changes
            .entry(hash[..2].into())
            .or_default()
            .insert(hash, revision);
    }

    /// Normal writes load one small shard; the original event is still read
    /// for every hit. Migrate a legacy history, or rebuild after loss of a
    /// referenced shard, by reading the original numbered events.
    pub(super) fn lookup(
        dir: &Path,
        base: &Workflow,
        latest: Option<&Event>,
        key: &str,
    ) -> Result<(Self, Option<u64>)> {
        let mut next = Self::default();
        let Some(last) = latest else {
            return Ok((next, None));
        };
        let hash = digest(key);
        let prefix = &hash[..2];
        if let Some(index) = &last.key_index
            && let Some(shard) = index.shard(dir, &last.view, prefix)
        {
            let found = shard.get(&hash).copied();
            if found.is_some_and(|n| n == 0 || n > last.view.revision) {
                return Err(Error::Unavailable);
            }
            next.directory.clone_from(&index.directory);
            next.changes.insert(prefix.into(), shard);
            return Ok((next, found));
        }
        for n in 1..=last.view.revision {
            let event = Repository::workflow_event(dir, base, n)?;
            next.insert(&event.idempotency_key, n);
        }
        let found = next
            .changes
            .get(prefix)
            .and_then(|shard| shard.get(&hash))
            .copied();
        Ok((next, found))
    }

    /// Failure to persist an optional shard leaves a legacy-format event.
    /// Never publish a partially populated directory or skip a key check.
    pub(super) fn seal(mut self, dir: &Path, view: &Workflow, key: &str) -> Option<KeyIndex> {
        self.insert(key, view.revision);
        for (prefix, shard) in self.changes {
            let bytes = serde_json::to_vec(&shard).ok()?;
            let hash = digest(&bytes);
            write_once(&dir.join("key-index").join(&hash), &bytes).ok()?;
            self.directory.insert(prefix, hash);
        }
        Some(KeyIndex {
            checksum: checksum(view, &self.directory).ok()?,
            directory: self.directory,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Import, InputFile, NewRun, write_json};
    use std::{env, sync::Barrier, thread};
    use uuid::Uuid;

    struct Fixture(Repository, String);

    impl Fixture {
        fn new() -> Self {
            let root = env::temp_dir().join(format!("genzu-history-{}", Uuid::new_v4()));
            let repo = Repository::open(root).unwrap();
            let snapshot = repo
                .import(
                    "test",
                    Import {
                        files: vec![InputFile {
                            source_set_id: "code".into(),
                            relative_path: "Review.java".into(),
                            text: "class Review {}".into(),
                            archive_origin: None,
                        }],
                        excluded: Some(vec![]),
                        vcs_origins: vec![],
                    },
                )
                .unwrap();
            let run = repo
                .create_run(
                    "test",
                    NewRun {
                        snapshot_id: snapshot.snapshot_id,
                        target: "設計書の確認".into(),
                        idempotency_key: "create".into(),
                    },
                )
                .unwrap();
            Self(repo, run.run_id)
        }

        fn save(&self, expected: u64, key: &str, value: &str) -> Result<Event> {
            self.0
                .append_workflow("test", &self.1, expected, key, digest(value), |_, _| {
                    Ok(None)
                })
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0.root);
        }
    }

    #[test]
    fn older_events_and_lost_shards_keep_original_replay_rules() {
        let fixture = Fixture::new();
        let (dir, mut view) = fixture.0.workflow_base("test", &fixture.1).unwrap();
        view.revision = 1;
        write_json(
            &dir.join("1"),
            &Event {
                view,
                idempotency_key: "old".into(),
                request_hash: digest("v1"),
                key_index: None,
                secret: None,
            },
        )
        .unwrap();
        let second = fixture.save(1, "new", "v2").unwrap();
        assert!(second.key_index.is_some());
        assert_eq!(fixture.save(0, "old", "v1").unwrap().view.revision, 1);
        assert!(matches!(
            fixture.save(2, "old", "different"),
            Err(Error::Conflict)
        ));
        assert!(matches!(
            fixture.save(1, "stale", "stale"),
            Err(Error::Conflict)
        ));
        fs::remove_dir_all(dir.join("key-index")).unwrap();
        assert_eq!(fixture.save(0, "old", "v1").unwrap().view.revision, 1);
        assert!(matches!(
            fixture.save(2, "new", "changed"),
            Err(Error::Conflict)
        ));
        // Request a new key in the lost shard to exercise the rebuild path.
        let key = (0..)
            .map(|i| format!("third-{i}"))
            .find(|k| digest(k)[..2] == digest("old")[..2])
            .unwrap();
        let third = fixture.save(2, &key, "v3").unwrap();
        let index = third.key_index.as_ref().unwrap();
        for key in ["old", "new", &key] {
            assert!(
                index
                    .shard(&dir, &third.view, &digest(key)[..2])
                    .unwrap()
                    .contains_key(&digest(key))
            );
        }
        assert_eq!(
            fixture
                .0
                .workflow_at("test", &fixture.1, 2)
                .unwrap()
                .revision,
            2
        );
        fs::remove_file(dir.join("2")).unwrap();
        assert!(matches!(
            fixture.save(3, "other", "v4"),
            Err(Error::Unavailable)
        ));
    }

    #[test]
    fn interrupted_restore_must_not_serve_a_revision_across_a_gap() {
        let fixture = Fixture::new();
        fixture.save(0, "first", "v1").unwrap();
        fixture.save(1, "second", "v2").unwrap();
        fixture.save(2, "third", "v3").unwrap();
        let run = &fixture.1;
        let (dir, _) = fixture.0.workflow_base("test", run).unwrap();
        let missing = dir.join("2");
        let pending = dir.join(".restoring");
        fs::rename(&missing, &pending).unwrap();
        let cold = Repository::open(fixture.0.root.clone()).unwrap();
        assert!(matches!(
            cold.workflow("test", run),
            Err(Error::Unavailable)
        ));
        assert!(matches!(
            cold.workflow_at("test", run, 3),
            Err(Error::Unavailable)
        ));
        assert!(matches!(
            fixture.save(0, "first", "v1"),
            Err(Error::Unavailable)
        ));
        // An empty staging directory is not a numbered event, either.
        fs::create_dir(&missing).unwrap();
        assert!(matches!(
            cold.workflow("test", run),
            Err(Error::Unavailable)
        ));
        assert!(matches!(
            cold.workflow_at("test", run, 3),
            Err(Error::Unavailable)
        ));
        fs::remove_dir(&missing).unwrap();
        fs::rename(&pending, &missing).unwrap();
        assert_eq!(cold.workflow_at("test", run, 3).unwrap().revision, 3);
        assert!(matches!(
            cold.workflow_at("test", run, 4),
            Err(Error::Missing)
        ));
        assert_eq!(fixture.save(0, "first", "v1").unwrap().view.revision, 1);
    }

    #[test]
    fn losing_writer_cannot_publish_a_replay_key() {
        let fixture = Fixture::new();
        let gate = Barrier::new(2);
        let save = |key: &str| {
            fixture
                .0
                .append_workflow("test", &fixture.1, 0, key, digest(key), |_, _| {
                    gate.wait();
                    Ok(None)
                })
        };
        let loser = thread::scope(|scope| {
            let left = scope.spawn(|| save("left"));
            let right = save("right");
            match (left.join().unwrap(), right) {
                (Ok(_), Err(Error::Conflict)) => "right",
                (Err(Error::Conflict), Ok(_)) => "left",
                other => panic!("not exactly one winner: {other:?}"),
            }
        });
        assert_eq!(fixture.save(1, loser, loser).unwrap().view.revision, 2);
        let winner = if loser == "right" { "left" } else { "right" };
        assert_eq!(fixture.save(0, winner, winner).unwrap().view.revision, 1);
    }
}
