//! A real backup of this PC, always into a disposable folder. Applies nothing to Windows.
//! UNWIPE_TEST=folder UNWIPE_ITEMS=a,b cargo test --release --test real -- --ignored --nocapture
use std::path::PathBuf;
use std::time::Instant;
use unwipe::destination::Destination;
use unwipe::known_folders::KnownFolders;
use unwipe::restore::{Target, open};
use unwipe::{Progress, backup, catalog, size_text};

#[test]
#[ignore]
fn round_trip_of_this_pc() {
    let base = PathBuf::from(std::env::var("UNWIPE_TEST").unwrap());
    let ids: Vec<String> = std::env::var("UNWIPE_ITEMS").unwrap().split(',').map(str::to_owned).collect();
    let cloud = std::env::var("UNWIPE_CLOUD").is_ok();
    let l = KnownFolders::this_pc();
    let items: Vec<_> = catalog::analyze(&l, &Progress::default()).into_iter().filter(|i| ids.contains(&i.id)).collect();
    assert_eq!(items.len(), ids.len());
    // A local folder treated as a cloud goes through rclone without touching Google Drive.
    let d = if let Ok(r) = std::env::var("UNWIPE_REMOTE") {
        Destination::Cloud(r)
    } else if cloud { Destination::Cloud(base.join("cloud").to_string_lossy().replace('\\', "/")) } else { Destination::Folder(base.join("hd")) };
    let password = format!("test-{}-{}", std::process::id(), 987_654_321);
    let t = Instant::now();
    let f = backup::save_in_parts(&items, &l, &d, &password, 200 << 20, &Progress::default()).unwrap();
    println!("saved in {:.1}s, written {}", t.elapsed().as_secs_f32(), size_text(f.written));
    for i in &f.manifest.items {
        println!("{}: {} in {} files, {} parts, failures {:?}", i.name, size_text(i.bytes), i.files, i.parts.len(), i.failures.iter().take(4).collect::<Vec<_>>());
    }
    assert_eq!(d.backups().unwrap().len(), 1);
    let a = open(&f.place, &password).unwrap();
    a.check(&Progress::default()).unwrap();
    println!("checked in {:.1}s", t.elapsed().as_secs_f32());
    if std::env::var("UNWIPE_CHECK_ONLY").is_ok() {
        return;
    }
    // Windows variables may hold API keys: they are not extracted, not even to a test folder.
    let v: Vec<String> = ids.into_iter().filter(|i| i != "windows").collect();
    a.restore(&v, &l, &Target::Test(base.join("back")), &Progress::default()).unwrap();
    println!("everything checked and extracted in {:.1}s", t.elapsed().as_secs_f32());
}

/// Read only: builds the list of programs of this PC and compares it with itself. Nothing may be missing.
#[test]
#[ignore]
fn programs_of_this_pc() {
    let d = tempfile::tempdir().unwrap();
    let l = KnownFolders::this_pc();
    println!("failures: {:?}", unwipe::lists::generate("programs", d.path(), &l).unwrap());
    println!("without winget: {}", std::fs::read_to_string(d.path().join("no-winget.json")).unwrap());
    let f = unwipe::lists::still_missing(d.path()).unwrap();
    assert!(f.is_empty(), "{f:?}");
}
