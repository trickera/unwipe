//! The safeguards of the disk cleanup, on folders created here inside `target`.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};
use unwipe::Progress;
use unwipe::disk::delete::{self, Outcome, IN_BIN};
use unwipe::disk::memory::Memory;
use unwipe::disk::rules::{analyze, judge_worktree, temporaries};
use unwipe::disk::*;

struct Tmp(PathBuf);
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn tmp(name: &str) -> Tmp {
    // Outside AppData, which is a zone without projects.
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join("tests").join(format!("{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    Tmp(p)
}

fn put(p: &Path, mb: usize) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, vec![b'x'; (mb << 20).max(3)]).unwrap();
}

fn make_older(p: &Path, days: u64) {
    if p.is_dir() {
        for e in fs::read_dir(p).unwrap().flatten() {
            make_older(&e.path(), days);
        }
    }
    use std::os::windows::fs::OpenOptionsExt;
    let mut perm = fs::metadata(p).unwrap().permissions();
    let ro = perm.readonly();
    #[allow(clippy::permissions_set_readonly_false)]
    if ro {
        perm.set_readonly(false);
        fs::set_permissions(p, perm.clone()).unwrap();
    }
    let f = fs::OpenOptions::new().write(true).custom_flags(0x0200_0000).open(p).unwrap();
    f.set_modified(SystemTime::now() - Duration::from_secs(days * 86_400)).unwrap();
    if ro {
        perm.set_readonly(true);
        fs::set_permissions(p, perm).unwrap();
    }
}

fn git(d: &Path, a: &[&str]) {
    let o = Command::new("git").arg("-C").arg(d).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"]).args(a).output().unwrap();
    assert!(o.status.success(), "git {a:?}: {}", String::from_utf8_lossy(&o.stderr));
}

fn repo(d: &Path) {
    fs::create_dir_all(d).unwrap();
    git(d, &["init", "-q", "-b", "main"]);
    fs::write(d.join(".gitignore"), "node_modules/\nbuilds/\n.env\n").unwrap();
    fs::write(d.join("a.txt"), "a").unwrap();
    git(d, &["add", "."]);
    git(d, &["commit", "-qm", "a"]);
}

fn scan(d: &Path) -> Vec<Item> {
    analyze(&[d.to_path_buf()], false, 60, &Progress::default()).unwrap().items
}

fn locate<'a>(v: &'a [Item], p: &Path) -> &'a Item {
    let k = key(p);
    v.iter().find(|i| i.id == k).unwrap_or_else(|| panic!("missing {k}: {:?}", v.iter().map(|i| &i.id).collect::<Vec<_>>()))
}

#[test]
fn generated_only_leaves_an_idle_project() {
    let t = tmp("generated");
    for (n, d) in [("old", 90), ("fresh", 5)] {
        put(&t.0.join(n).join("package.json"), 0);
        put(&t.0.join(n).join("package-lock.json"), 0);
        put(&t.0.join(n).join("node_modules/x/a.bin"), 12);
        make_older(&t.0.join(n), d);
    }
    // Touching generated files does not make the project look recent.
    put(&t.0.join("old/node_modules/x/b.bin"), 0);
    // Without package.json next to it, node_modules is not recognized.
    put(&t.0.join("stray/node_modules/a.bin"), 12);
    let v = scan(&t.0);
    let old = locate(&v, &t.0.join("old/node_modules"));
    assert_eq!((old.verdict, &old.action), (Verdict::Delete, &Action::Direct));
    assert_eq!(locate(&v, &t.0.join("fresh/node_modules")).verdict, Verdict::DontTouch);
    assert!(!v.iter().any(|i| i.id == key(&t.0.join("stray/node_modules"))));
    assert_eq!(locate(&v, &t.0.join("old")).verdict, Verdict::Review, "a whole project is never green");

    assert!(matches!(delete::execute(old, 60, false), Ok(Outcome::Deleted { .. })));
    assert!(!t.0.join("old/node_modules").exists());
    assert!(t.0.join("old/package.json").exists());
}

#[test]
fn worktrees() {
    let t = tmp("wt");
    let p = t.0.join("main");
    repo(&p);
    for n in ["clean", "dirty", "ahead", "secret", "recent", "locked"] {
        git(&p, &["worktree", "add", "-q", "-b", n, &t.0.join(n).to_string_lossy()]);
    }
    fs::write(t.0.join("dirty/new.txt"), "x").unwrap();
    fs::write(t.0.join("ahead/b.txt"), "x").unwrap();
    git(&t.0.join("ahead"), &["add", "."]);
    git(&t.0.join("ahead"), &["commit", "-qm", "b"]);
    fs::write(t.0.join("secret/.env"), "x").unwrap();
    fs::create_dir_all(t.0.join("clean/node_modules")).unwrap();
    fs::write(t.0.join("clean/node_modules/x"), "x").unwrap();
    git(&p, &["worktree", "lock", &t.0.join("locked").to_string_lossy()]);
    for n in ["clean", "dirty", "ahead", "secret", "locked", "main"] {
        make_older(&t.0.join(n), 90);
    }
    let verdict = |n: &str| {
        let c = t.0.join(n);
        judge_worktree(&c, now() - if n == "recent" { 0 } else { 90 * DAY }, 60)
    };
    assert_eq!(verdict("clean").0, Verdict::Delete);
    for (n, txt) in [("dirty", "uncommitted"), ("ahead", "unmerged"), ("secret", ".env")] {
        let r = verdict(n);
        assert_eq!((r.0, r.3), (Verdict::Review, Action::RecycleBin), "{n}");
        assert!(r.1.contains(txt), "{n}: {}", r.1);
    }
    assert_eq!(verdict("recent").0, Verdict::DontTouch);
    assert_eq!(verdict("locked").0, Verdict::DontTouch);

    let v = scan(&t.0);
    let clean = locate(&v, &t.0.join("clean")).clone();
    assert_eq!(clean.verdict, Verdict::Delete);

    // It became dirty after the scan: the safeguard holds.
    fs::write(t.0.join("clean/later.txt"), "x").unwrap();
    assert!(delete::execute(&clean, 60, false).is_err());
    assert!(t.0.join("clean/a.txt").exists());
    fs::remove_file(t.0.join("clean/later.txt")).unwrap();

    match delete::execute(&clean, 60, false) {
        Ok(Outcome::Deleted { warning, .. }) => assert_eq!(warning, None),
        Ok(_) => panic!(),
        Err(e) => panic!("{e}"),
    }
    assert!(!t.0.join("clean").exists());
    let o = Command::new("git").arg("-C").arg(&p).args(["worktree", "list"]).output().unwrap();
    let l = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(!l.contains("/clean ") && l.contains("/dirty "), "{l}");
    let b = Command::new("git").arg("-C").arg(&p).args(["branch", "--list", "clean"]).output().unwrap();
    assert!(!b.stdout.is_empty(), "the branch must stay");
}

#[test]
fn deletion_safeguards() {
    let home = unwipe::disk::scan::home();
    for p in [
        PathBuf::from("C:\\"),
        PathBuf::from("D:\\"),
        PathBuf::from("C:\\Windows"),
        PathBuf::from("C:\\Windows\\System32"),
        PathBuf::from("C:\\Users"),
        PathBuf::from("C:\\Program Files"),
        home.clone(),
        home.join("Desktop"),
        home.join("AppData\\Local"),
        home.join(".claude"),
        home.join(".claude\\skills"),
        std::env::current_exe().unwrap().parent().unwrap().to_path_buf(),
    ] {
        assert!(delete::check_deletable(&p).is_err(), "{}", p.display());
    }
}

#[test]
fn junction_does_not_take_its_target() {
    let t = tmp("junction");
    put(&t.0.join("outside/important.txt"), 0);
    put(&t.0.join("proj/package.json"), 0);
    put(&t.0.join("proj/package-lock.json"), 0);
    put(&t.0.join("proj/node_modules/a.bin"), 12);
    let (link, target) = (t.0.join("proj/node_modules/link"), t.0.join("outside"));
    let ok = Command::new("cmd").args(["/C", "mklink", "/J"]).arg(link.components().collect::<PathBuf>()).arg(&target).output().unwrap();
    assert!(ok.status.success());
    assert!(delete::check_deletable(&link).is_err());
    for f in ["package.json", "package-lock.json"] {
        make_older(&t.0.join("proj").join(f), 90);
    }
    let v = scan(&t.0);
    let i = locate(&v, &t.0.join("proj/node_modules"));
    assert!(delete::execute(i, 60, false).is_ok());
    assert!(!t.0.join("proj/node_modules").exists());
    assert!(t.0.join("outside/important.txt").exists());
}

#[test]
fn in_use_deletes_nothing() {
    let t = tmp("last_used");
    put(&t.0.join("p/package.json"), 0);
    put(&t.0.join("p/package-lock.json"), 0);
    put(&t.0.join("p/node_modules/a.bin"), 12);
    put(&t.0.join("p/node_modules/b.bin"), 0);
    make_older(&t.0.join("p"), 90);
    let v = scan(&t.0);
    let i = locate(&v, &t.0.join("p/node_modules"));
    use std::os::windows::fs::OpenOptionsExt;
    let held = fs::OpenOptions::new().read(true).share_mode(0).open(t.0.join("p/node_modules/a.bin")).unwrap();
    assert!(delete::execute(i, 60, false).is_err());
    assert!(t.0.join("p/node_modules/b.bin").exists());
    drop(held);
    assert!(delete::execute(i, 60, false).is_ok());
}

#[test]
fn new_temporary_stays() {
    let t = tmp("temp");
    put(&t.0.join("old/a"), 0);
    make_older(&t.0.join("old"), 10);
    put(&t.0.join("mixed/a"), 0);
    put(&t.0.join("mixed/b"), 0);
    make_older(&t.0.join("mixed"), 10);
    put(&t.0.join("mixed/b"), 0);
    put(&t.0.join("fresh"), 0);
    put(&t.0.join("my-render/a"), 21);
    put(&t.0.join("ab12cd34.xyz/a"), 21);
    put(&t.0.join("proof/repo/.git/HEAD"), 0);
    for n in ["my-render", "ab12cd34.xyz", "proof"] {
        make_older(&t.0.join(n), 10);
    }
    let v = temporaries(&t.0);
    let i = v.iter().find(|i| i.verdict == Verdict::Delete).unwrap().clone();
    let mut c = i.paths.clone();
    c.sort();
    assert_eq!(c, vec![t.0.join("ab12cd34.xyz"), t.0.join("old")]);
    let rest: Vec<_> = v.iter().filter(|i| i.verdict == Verdict::Review).map(|i| (i.paths[0].clone(), i.action.clone())).collect();
    assert_eq!(rest, vec![(t.0.join("proof"), Action::RecycleBin), (t.0.join("my-render"), Action::RecycleBin)]);
    // In use again between the scan and the click.
    put(&t.0.join("old/c"), 0);
    let _ = delete::execute(&i, 60, false);
    assert!(t.0.join("old/a").exists());
}

#[test]
fn windows_recycle_bin() {
    let t = tmp("junk");
    let p = t.0.join(format!("unwipe-proof-{}.txt", std::process::id()));
    put(&p, 0);
    let i = game(&p, Verdict::Review, 3);
    assert!(matches!(delete::execute(&i, 60, false), Ok(Outcome::Deleted { destination: IN_BIN, .. })));
    assert!(!p.exists());
    let mine: Vec<_> = trash::os_limited::list().unwrap().into_iter().filter(|x| x.original_path() == p).collect();
    assert_eq!(mine.len(), 1);
    trash::os_limited::purge_all(mine).unwrap();
}

fn game(p: &Path, verdict: Verdict, size: u64) -> Item {
    Item { id: key(p), name: "x".into(), paths: vec![p.into()], size, last_used: None, cat: Category::Game, verdict, reason: String::new(), details: vec![], action: Action::RecycleBin, kept: None }
}

#[test]
fn memory_learns() {
    let t = tmp("mem");
    let filename = t.0.join("m.json");
    let mut m = Memory::open(filename.clone());
    let mut v = vec![game(Path::new("C:\\Games\\Overwatch"), Verdict::Review, 100), game(Path::new("C:\\Games\\Other"), Verdict::Review, 100)];
    m.keep(&v[0]);
    m.save().unwrap();
    let mut m = Memory::open(filename.clone());
    m.apply(&mut v);
    assert!(v[0].kept.is_some() && v[1].kept.is_none());
    // Kept by click does not come back even if it grows.
    v[0].size = 1000;
    m.apply(&mut v);
    assert!(v[0].kept.is_some());
    // Three cleanups on different days without deleting: stops suggesting. On the same day it counts once.
    for d in 0..3 {
        m.learn(&v, &[]);
        m.learn(&v, &[]);
        assert_eq!(m.keep.contains_key(&v[1].id), d == 2);
        if let Some(e) = m.ignored.get_mut(&v[1].id) {
            e.1 -= 1;
        }
    }
    m.apply(&mut v);
    assert!(v[1].kept.is_some());
    // What was learned by itself comes back if it grows by more than half.
    v[1].size = 151;
    m.apply(&mut v);
    assert!(v[1].kept.is_none());
    // Something generated that came back after being deleted becomes "don't touch".
    let mut g = game(Path::new("C:\\p\\node_modules"), Verdict::Delete, 9);
    g.cat = Category::Regenerable;
    m.register(&g, "deleted for good");
    let mut g = vec![g];
    m.apply(&mut g);
    assert_eq!(g[0].verdict, Verdict::DontTouch);
    // A corrupted memory does not bring the app down nor vanish without leaving a copy.
    fs::write(&filename, "{broken").unwrap();
    assert!(Memory::open(filename.clone()).keep.is_empty());
    assert!(filename.with_extension("corrupted.json").exists());
}

#[test]
fn small_things() {
    assert_eq!(date(1_798_243_200), "2026-12-26");
    assert!(inside("c:\\a\\b", "c:\\a") && !inside("c:\\ab", "c:\\a"));
    let v = [game(Path::new("C:\\a"), Verdict::Delete, 10), game(Path::new("C:\\a\\b\\c"), Verdict::Delete, 4), game(Path::new("C:\\ab"), Verdict::Delete, 1)];
    assert_eq!(total_size(v.iter()), 11);
    assert_eq!(programs::split_command(r#""C:\a b\u.exe" --x "y z""#), (r"C:\a b\u.exe".into(), r#"--x "y z""#.into()));
    assert_eq!(programs::split_command(r"C:\a b\u.exe /S"), (r"C:\a b\u.exe".into(), "/S".into()));
    assert_eq!(programs::acf_value("\t\"name\"\t\t\"Game X\"", "name"), Some("Game X"));
}

#[test]
fn backup_of_this_app_never_leaves() {
    let t = tmp("backup");
    let b = t.0.join("stored/Unwipe 2026");
    put(&b.join("manifest.age"), 0);
    put(&b.join("item-01.001"), 12);
    make_older(&t.0.join("stored"), 90);
    let v = scan(&t.0);
    assert_eq!(locate(&v, &b).verdict, Verdict::DontTouch);
    for p in [&b, &t.0.join("stored")] {
        assert!(delete::check_deletable(p).is_err());
    }
}

#[test]
fn canceled_scan_is_not_a_list() {
    let t = tmp("canceled");
    let p = Progress::default();
    p.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(analyze(&[t.0.clone()], false, 60, &p).is_none());
}
