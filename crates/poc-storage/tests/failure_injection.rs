//! Failure-injection tests: partial writes, crashes, corruption, and
//! unavailable providers must never corrupt unrelated operational records.

use chrono::Utc;
use poc_core::actors::Actor;
use poc_core::domain::Project;
use poc_core::events::EventEnvelope;
use poc_core::ids::ProjectId;
use poc_storage::Storage;
use serde_json::json;

fn storage(dir: &std::path::Path) -> Storage {
    let storage = Storage::open(dir.join("cockpit.sqlite3")).unwrap();
    storage.migrate().unwrap();
    storage
}

#[test]
fn duplicate_entity_version_rolls_back_the_whole_event_write() {
    let dir = tempfile::tempdir().unwrap();
    let storage = storage(dir.path());
    let actor = Actor::operator_a();
    let first = EventEnvelope::new(
        &actor,
        "project",
        "proj-1",
        "upserted",
        json!({ "snapshot": {} }),
        1,
        Utc::now(),
    );
    storage.enqueue_event(&first).unwrap();

    // A second event claiming the same entity version must fail atomically:
    // no orphan outbox row, no version bump.
    let second = EventEnvelope::new(
        &actor,
        "project",
        "proj-1",
        "upserted",
        json!({ "snapshot": {} }),
        1,
        Utc::now(),
    );
    assert!(storage.enqueue_event(&second).is_err());
    assert_eq!(storage.outbox_stats().unwrap().pending, 1);
    assert_eq!(storage.entity_version("project", "proj-1").unwrap(), 1);
}

#[test]
fn committed_outbox_events_survive_a_process_crash() {
    let dir = tempfile::tempdir().unwrap();
    let actor = Actor::operator_a();
    {
        let storage = storage(dir.path());
        let event = EventEnvelope::new(
            &actor,
            "project",
            "proj-1",
            "upserted",
            json!({ "snapshot": {} }),
            1,
            Utc::now(),
        );
        storage.enqueue_event(&event).unwrap();
        // Dropping without syncing is the crash boundary.
    }
    let reopened = Storage::open(dir.path().join("cockpit.sqlite3")).unwrap();
    let pending = reopened.pending_events(10).unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].envelope.entity_id, "proj-1");
}

#[test]
fn a_corrupted_database_file_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("broken.sqlite3");
    std::fs::write(&path, b"this is definitely not a sqlite database").unwrap();
    let result = Storage::open(&path).and_then(|storage| storage.migrate());
    assert!(result.is_err());
}

#[test]
fn an_unavailable_sync_transport_leaves_local_records_intact() {
    let dir = tempfile::tempdir().unwrap();
    let storage = storage(dir.path());
    let actor = Actor::operator_a();
    let project = Project::new(ProjectId::new("proj-1").unwrap(), "Project", Utc::now());
    storage.upsert_project(&project, &actor).unwrap();

    let not_a_directory = dir.path().join("transport.txt");
    std::fs::write(&not_a_directory, b"x").unwrap();
    assert!(storage
        .sync_with_peer(&not_a_directory, "operator-a")
        .is_err());

    // Local data is untouched by the transport failure.
    assert!(storage.get_project(&project.id).unwrap().is_some());
    assert_eq!(storage.integrity_check().unwrap(), "ok");
}
