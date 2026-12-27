//! A real conversation with the installed AIs, only with made-up data.
//! UNWIPE_AI=Claude cargo test --test ai -- --ignored --nocapture
use std::fs;
use unwipe::ai::{Assistant, question, ask_ai, forbidden};
use unwipe::{Progress, catalog, known_folders::KnownFolders};

#[test]
#[ignore]
fn the_ai_answers_every_item() {
    let assistant = std::env::var("UNWIPE_AI").unwrap_or("Claude".into());
    let root = std::env::temp_dir().join(format!("unwipe-ai-test-{}-{assistant}", std::process::id()));
    let l = KnownFolders::for_test(&root);
    for (p, n) in [(".claude/projects/shop/a.jsonl", 3000), (".ssh/id_ed25519", 100), ("Documents/recipes/cake.txt", 900), ("Documents/installers/game-setup.exe", 9_000_000)] {
        let a = l.folder("HOME").join(p);
        fs::create_dir_all(a.parent().unwrap()).unwrap();
        fs::write(a, vec![b'x'; n]).unwrap();
    }
    let released = root.join("note.txt");
    fs::write(&released, "ALLOWED-PHRASE").unwrap();
    let key = root.join("my.pem");
    fs::write(&key, "SECRET-PHRASE").unwrap();
    assert!(forbidden(&key));
    let items: Vec<_> = catalog::analyze(&l, &Progress::default()).into_iter().filter(|i| i.roots.iter().any(|r| r.starts_with(&root))).collect();
    let q = question(&items, &[released, key], &l);
    assert!(q.contains("ALLOWED-PHRASE") && !q.contains("SECRET-PHRASE") && !q.contains(".ssh"), "{q}");
    let asked = items.iter().filter(|i| i.cat != catalog::Category::Secret).count();
    let start = std::time::Instant::now();
    let r = ask_ai(Assistant::ALL.into_iter().find(|x| format!("{x:?}") == assistant).unwrap(), &q, false);
    fs::remove_dir_all(&root).unwrap();
    println!("{assistant}: {:.1}s {r:#?}", start.elapsed().as_secs_f32());
    assert_eq!(r.unwrap().len(), asked);
}

/// The same for the disk cleanup: an obvious cache and a folder of photos.
#[test]
#[ignore]
fn advice_about_the_disk() {
    use unwipe::disk::{Action, Category, Item, Verdict};
    let assistant = std::env::var("UNWIPE_AI").unwrap_or("Claude".into());
    let i = |name: &str, p: &str, cat| Item { id: p.into(), name: name.into(), paths: vec![p.into()], size: 5 << 30, last_used: Some(1_700_000_000), cat, verdict: Verdict::Review, reason: String::new(), details: vec![], action: Action::RecycleBin, kept: None };
    let v = [i("npm-cache", r"D:\x\npm-cache", Category::Cache), i("Wedding photos", r"D:\Wedding photos", Category::BigFolder)];
    let q = unwipe::ai::disk_question(&v.iter().collect::<Vec<_>>(), &KnownFolders::this_pc());
    let r = ask_ai(Assistant::ALL.into_iter().find(|x| format!("{x:?}") == assistant).unwrap(), &q, true).unwrap();
    println!("{r:#?}");
    assert_eq!(r.iter().map(|c| (c.n, c.take)).collect::<Vec<_>>(), [(0, false), (1, true)]);
}
