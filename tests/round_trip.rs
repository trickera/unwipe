use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use unwipe::catalog::{Category, Item, analyze};
use unwipe::destination::Destination;
use unwipe::known_folders::KnownFolders;
use unwipe::restore::{Target, open};
use unwipe::scan::outside;
use unwipe::{Progress, backup};

const PASSWORD: &str = "test-only-password";

fn put(p: &Path, t: impl AsRef<[u8]>) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, t).unwrap();
}

fn fingerprint(p: &Path) -> BTreeMap<String, Vec<u8>> {
    fn descends(p: &Path, root: &Path, m: &mut BTreeMap<String, Vec<u8>>) {
        for e in fs::read_dir(p).unwrap().flatten() {
            let c = e.path();
            if c.is_dir() { descends(&c, root, m) } else { m.insert(c.strip_prefix(root).unwrap().display().to_string(), fs::read(&c).unwrap()); }
        }
    }
    let mut m = BTreeMap::new();
    descends(p, p, &mut m);
    m
}

/// A fake PC with accents, an empty file, a long path and data that does not compress.
fn pc(root: &Path) -> KnownFolders {
    let l = KnownFolders::for_test(root);
    let h = l.folder("HOME");
    put(&h.join(r".claude\projects\C--Users-test-game\conversation.jsonl"), "{\"hi\":1}\n".repeat(5000));
    put(&h.join(r".claude\cache\junk.bin"), "x");
    put(&h.join(".claude.json"), "{}");
    put(&h.join(r".claude\mémoire\café.md"), "");
    let mut s = 1u64;
    let noise: Vec<u8> = (0..3_000_000).map(|_| { s ^= s << 13; s ^= s >> 7; s ^= s << 17; s as u8 }).collect();
    put(&h.join(r".claude\image.bin"), noise);
    put(&h.join(".claude").join("a".repeat(120)).join("b".repeat(120)).join("deep.txt"), "far");
    put(&l.folder("LOCAL").join(r"Google\Chrome\User Data\Default\Preferences"), r#"{"account_info":[],"profile":{"name":"Work"}}"#);
    put(&l.folder("LOCAL").join(r"Google\Chrome\User Data\Default\Cache\x"), "junk");
    put(&l.folder("DESKTOP").join(r"game\.git\config"), "[core]\n");
    put(&l.folder("DESKTOP").join(r"game\node_modules\x.js"), "junk");
    put(&h.join(r".ssh\config"), "fake");
    l
}

fn only(v: Vec<Item>, ids: &[&str]) -> Vec<Item> {
    v.into_iter().filter(|i| ids.contains(&i.id.as_str())).collect()
}

#[test]
fn analysis_finds_warns_and_leaves_cache_out() {
    let t = tempfile::tempdir().unwrap();
    let v = analyze(&pc(t.path()), &Progress::default());
    let finds = |id: &str| v.iter().find(|i| i.id == id).unwrap();
    assert_eq!(finds("claude-code").files, 5);
    assert!(finds("claude-code").warnings[0].contains("(test)"));
    assert_eq!(finds("chrome").files, 1);
    assert!(finds("chrome").warnings[1].contains("Work"));
    assert!(finds("folder-desktop").warnings[0].contains("game"));
    assert_eq!(finds("folder-desktop").files, 1);
    assert_eq!(finds("keys").bytes, 0, "the analysis does not measure keys");
    assert!(v.iter().filter(|i| i.cat.default_on()).all(|i| matches!(i.cat, Category::Ai | Category::Browser | Category::Look)));
}

#[test]
fn round_trip_is_identical_across_parts() {
    let t = tempfile::tempdir().unwrap();
    let l = pc(&t.path().join("old"));
    let items = only(analyze(&l, &Progress::default()), &["claude-code", "keys"]);
    let hd = Destination::Folder(t.path().join("hd"));
    let end = backup::save_in_parts(&items, &l, &hd, PASSWORD, 1 << 20, &Progress::default()).unwrap();
    let claude = end.manifest.items.iter().find(|i| i.id == "claude-code").unwrap();
    assert!(claude.parts.len() >= 3);
    assert!(end.manifest.items.iter().all(|i| i.failures.is_empty()));
    assert_eq!(hd.backups().unwrap().len(), 1);

    // Nothing readable in the backup folder.
    for (n, b) in fingerprint(&t.path().join("hd")) {
        assert!(n.ends_with("README.txt") || !String::from_utf8_lossy(&b).contains("conversation.jsonl"), "{n}");
    }
    assert_eq!(open(&end.place, "some-other-password").err().unwrap().to_string(), "wrong password");

    let a = open(&end.place, PASSWORD).unwrap();
    a.check(&Progress::default()).unwrap();
    // New PC, another place.
    let fresh = KnownFolders::for_test(&t.path().join("fresh"));
    put(&fresh.folder("HOME").join(r".claude\older.txt"), "was already here");
    let ids: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
    let warnings = a.restore(&ids, &fresh, &Target::Original, &Progress::default()).unwrap();
    let mut expected = fingerprint(&l.folder("HOME").join(".claude"));
    expected.retain(|k, _| !k.starts_with("cache"));
    assert_eq!(fingerprint(&fresh.folder("HOME").join(".claude")), expected);
    assert_eq!(fs::read(fresh.folder("HOME").join(r".ssh\config")).unwrap(), b"fake");
    assert_eq!(warnings.len(), 1);
    let kept_dir = fs::read_dir(fresh.folder("HOME")).unwrap().flatten().find(|e| e.file_name().to_string_lossy().contains("before-unwipe")).unwrap();
    assert!(kept_dir.path().join("older.txt").exists());

    let sep = t.path().join("separate");
    a.restore(&ids, &fresh, &Target::Test(sep.clone()), &Progress::default()).unwrap();
    assert_eq!(fingerprint(&sep.join(r"HOME\.claude")), expected);
}

#[test]
fn damaged_part_restores_nothing_and_touches_nothing() {
    let t = tempfile::tempdir().unwrap();
    let l = pc(t.path());
    let items = only(analyze(&l, &Progress::default()), &["claude-code"]);
    let end = backup::save_in_parts(&items, &l, &Destination::Folder(t.path().join("hd")), PASSWORD, 1 << 20, &Progress::default()).unwrap();
    let Destination::Folder(p) = &end.place else { unreachable!() };
    let last_time = p.join(&end.manifest.items[0].parts.last().unwrap().name);
    let mut b = fs::read(&last_time).unwrap();
    let end_b = b.len() - 1;
    b[end_b] ^= 1;
    fs::write(&last_time, b).unwrap();
    let a = open(&end.place, PASSWORD).unwrap();
    assert!(a.check(&Progress::default()).is_err());
    let before = fingerprint(&l.folder("HOME"));
    assert!(a.restore(&["claude-code".into()], &l, &Target::Original, &Progress::default()).is_err());
    assert_eq!(fingerprint(&l.folder("HOME")), before);
}

#[test]
fn open_database_is_consistent_and_held_file_is_noted() {
    use std::os::windows::fs::OpenOptionsExt;
    let t = tempfile::tempdir().unwrap();
    let l = KnownFolders::for_test(t.path());
    let d = l.folder("HOME").join(".ai-memory");
    fs::create_dir_all(&d).unwrap();
    let c = rusqlite::Connection::open(d.join("m.db")).unwrap();
    c.execute_batch("pragma journal_mode=wal; pragma wal_autocheckpoint=0; create table a(x); insert into a values(1),(2),(3);").unwrap();
    put(&d.join("held.txt"), "x");
    let _held = fs::OpenOptions::new().read(true).share_mode(0).open(d.join("held.txt")).unwrap();
    let items = only(analyze(&l, &Progress::default()), &["ai-memory"]);
    let end = backup::save(&items, &l, &Destination::Folder(t.path().join("hd")), PASSWORD, &Progress::default()).unwrap();
    let s = &end.manifest.items[0];
    assert_eq!((s.files, s.failures.len()), (1, 1), "{:?}", s.failures);
    assert!(s.failures[0].contains("held.txt: open in another program"));
    let sep = t.path().join("sep");
    open(&end.place, PASSWORD).unwrap().restore(&["ai-memory".into()], &l, &Target::Test(sep.clone()), &Progress::default()).unwrap();
    let n: i64 = rusqlite::Connection::open(sep.join(r"HOME\.ai-memory\m.db")).unwrap().query_row("select count(*) from a", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 3);
}

/// Electron apps open the database in exclusive mode. This once froze a real backup forever.
#[test]
fn exclusive_database_does_not_freeze_the_backup() {
    let t = tempfile::tempdir().unwrap();
    let l = KnownFolders::for_test(t.path());
    let d = l.folder("HOME").join(".ai-memory");
    fs::create_dir_all(&d).unwrap();
    let c = rusqlite::Connection::open(d.join("m.db")).unwrap();
    c.execute_batch("create table a(x); pragma locking_mode=exclusive; pragma journal_mode=wal; pragma wal_autocheckpoint=0; insert into a values(1);").unwrap();
    let items = only(analyze(&l, &Progress::default()), &["ai-memory"]);
    let start = std::time::Instant::now();
    let end = backup::save(&items, &l, &Destination::Folder(t.path().join("hd")), PASSWORD, &Progress::default()).unwrap();
    assert!(start.elapsed().as_secs() < 20);
    assert!(end.manifest.items[0].failures.iter().any(|f| f.contains("m.db: ")), "{:?}", end.manifest.items[0].failures);
    open(&end.place, PASSWORD).unwrap().check(&Progress::default()).unwrap();
}

#[test]
fn folder_link_comes_back_as_a_link() {
    let t = tempfile::tempdir().unwrap();
    let l = pc(t.path());
    let (skill, from) = (l.folder("HOME").join(r".agents\skills\café & co"), l.folder("HOME").join(r".claude\skills\café & co"));
    put(&skill.join("SKILL.md"), "hi");
    assert!(unwipe::system::link_folder(&from, &skill));
    let items = only(analyze(&l, &Progress::default()), &["claude-code"]);
    let end = backup::save(&items, &l, &Destination::Folder(t.path().join("hd")), PASSWORD, &Progress::default()).unwrap();
    assert!(end.manifest.items[0].failures.is_empty(), "{:?}", end.manifest.items[0].failures);
    fs::remove_dir(&from).unwrap();
    fs::rename(l.folder("HOME").join(".claude"), t.path().join("outside")).unwrap();
    let v = open(&end.place, PASSWORD).unwrap().restore(&["claude-code".into()], &l, &Target::Original, &Progress::default()).unwrap();
    assert!(fs::symlink_metadata(&from).unwrap().file_type().is_symlink(), "{v:?}");
    assert_eq!(fs::read(from.join("SKILL.md")).unwrap(), b"hi");
}

#[test]
fn canceling_leaves_no_half_backup() {
    let t = tempfile::tempdir().unwrap();
    let l = pc(t.path());
    let items = only(analyze(&l, &Progress::default()), &["claude-code"]);
    let p = Progress::default();
    p.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(backup::save(&items, &l, &Destination::Folder(t.path().join("hd")), PASSWORD, &p).is_err());
    assert_eq!(fs::read_dir(t.path().join("hd")).unwrap().count(), 0);
}

#[test]
fn paths() {
    let l = KnownFolders::for_test(Path::new(r"C:\t"));
    let p = l.folder("ROAMING").join("Code");
    assert_eq!(l.neutral(&p), r"{ROAMING}\Code");
    assert_eq!(l.real(r"{ROAMING}\Code"), Some(p));
    assert_eq!(l.real(r"{HOME}\..\other"), None);
    assert_eq!(l.real(r"C:\a\..\b"), None);
    assert_eq!(l.real(r"{NOTHING}\x"), None);
    let r = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert!(outside(&r(&["**/Cache"]), Path::new(r"Default\cache")));
    assert!(!outside(&r(&["cache"]), Path::new(r"Default\cache")));
    assert!(outside(&r(&["user_data*"]), Path::new("user_data#2")));
}
