mod common;

use common::TestRepo;
use ym_core::*;

fn file<'a>(d: &'a CommitDetails, path: &str) -> &'a FileChange {
    d.files
        .iter()
        .find(|f| f.path == path)
        .unwrap_or_else(|| panic!("{path} not in {:#?}", d.files))
}

#[test]
fn root_commit_and_message() {
    let r = TestRepo::new();
    r.write("a.txt", "1\n2\n");
    r.git(&["add", "."]);
    r.git(&[
        "commit",
        "-q",
        "-m",
        "Subject line\n\nBody line 1\nBody line 2",
    ]);
    let id = r.rev("HEAD");
    let d = r.open().details(&DiffTarget::Commit(id.clone())).unwrap();
    let c = d.commit.as_ref().unwrap();
    assert_eq!(c.id, id);
    assert_eq!(c.summary, "Subject line");
    assert_eq!(d.message, "Subject line\n\nBody line 1\nBody line 2");
    let f = file(&d, "a.txt");
    assert_eq!(f.kind, ChangeKind::Added);
    assert_eq!((f.additions, f.deletions), (Some(2), Some(0)));

    let diff = r
        .open()
        .file_diff(&DiffTarget::Commit(id), "a.txt", 3)
        .unwrap();
    assert_eq!(diff.hunks.len(), 1);
    assert_eq!(diff.hunks[0].lines.len(), 2);
    assert_eq!(diff.hunks[0].lines[1].new_line, Some(2));
}

#[test]
fn commit_rename_binary_delete() {
    let r = TestRepo::new();
    let body: String = (0..30).map(|i| format!("line {i}\n")).collect();
    r.write("old.txt", &body);
    r.write("gone.txt", "bye\n");
    r.write_bytes("bin.dat", b"\0\x01\x02binary");
    r.git(&["add", "."]);
    r.commit("one");
    r.git(&["mv", "old.txt", "new.txt"]);
    r.write("new.txt", &format!("{body}extra\n"));
    r.git(&["rm", "-q", "gone.txt"]);
    r.write_bytes("bin.dat", b"\0\x01\x03binary2");
    r.git(&["add", "."]);
    let id = r.commit("two");

    let repo = r.open();
    let d = repo.details(&DiffTarget::Commit(id.clone())).unwrap();
    assert_eq!(d.files.len(), 3, "{:#?}", d.files);
    let f = file(&d, "new.txt");
    assert_eq!(f.kind, ChangeKind::Renamed);
    assert_eq!(f.old_path.as_deref(), Some("old.txt"));
    assert_eq!((f.additions, f.deletions), (Some(1), Some(0)));
    let b = file(&d, "bin.dat");
    assert!(b.binary);
    assert_eq!(b.additions, None);
    assert_eq!(file(&d, "gone.txt").kind, ChangeKind::Deleted);

    let diff = repo
        .file_diff(&DiffTarget::Commit(id.clone()), "new.txt", 1)
        .unwrap();
    assert_eq!(diff.old_path.as_deref(), Some("old.txt"));
    assert_eq!(diff.hunks.len(), 1);
    let added: Vec<_> = diff.hunks[0]
        .lines
        .iter()
        .filter(|l| l.kind == DiffLineKind::Added)
        .collect();
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].text, "extra");
    assert_eq!(added[0].new_line, Some(31));

    let diff = repo
        .file_diff(&DiffTarget::Commit(id.clone()), "bin.dat", 3)
        .unwrap();
    assert!(diff.binary);
    assert!(diff.hunks.is_empty());

    let diff = repo
        .file_diff(&DiffTarget::Commit(id), "gone.txt", 3)
        .unwrap();
    assert_eq!(diff.hunks[0].lines[0].kind, DiffLineKind::Removed);
}

#[test]
fn merge_commit_diffs_against_first_parent() {
    let r = TestRepo::new();
    r.commit_file("base", "b\n", "base");
    r.git(&["checkout", "-q", "-b", "side"]);
    r.commit_file("side.txt", "s\n", "side");
    r.git(&["checkout", "-q", "main"]);
    r.commit_file("main.txt", "m\n", "main");
    r.git(&["merge", "-q", "--no-ff", "side", "-m", "merge"]);
    let d = r
        .open()
        .details(&DiffTarget::Commit(r.rev("HEAD")))
        .unwrap();
    assert_eq!(d.files.len(), 1);
    assert_eq!(d.files[0].path, "side.txt");
}

#[test]
fn range() {
    let r = TestRepo::new();
    let a = r.commit_file("f", "1\n", "a");
    r.commit_file("g", "1\n", "b");
    let c = r.commit_file("f", "2\n", "c");
    let t = DiffTarget::Range { from: a, to: c };
    let d = r.open().details(&t).unwrap();
    assert!(d.commit.is_none());
    assert_eq!(d.files.len(), 2);
    let diff = r.open().file_diff(&t, "f", 3).unwrap();
    assert_eq!(diff.hunks[0].lines.len(), 2);
}

#[test]
fn uncommitted_with_untracked_and_conflicts() {
    let r = TestRepo::new();
    r.commit_file("f", "base\n", "base");
    r.commit_file("keep", "k\n", "keep");
    r.git(&["checkout", "-q", "-b", "other"]);
    r.commit_file("f", "other\n", "other");
    r.git(&["checkout", "-q", "main"]);
    r.commit_file("f", "main\n", "main");
    assert!(!r.git_ok(&["merge", "other"]));
    r.write("keep", "k2\n");
    r.write("untracked.txt", "a\nb\nc");
    r.write_bytes("untracked.bin", b"\0\0");

    let repo = r.open();
    let d = repo.details(&DiffTarget::Uncommitted).unwrap();
    assert_eq!(file(&d, "f").kind, ChangeKind::Conflicted);
    assert_eq!(file(&d, "keep").kind, ChangeKind::Modified);
    let u = file(&d, "untracked.txt");
    assert_eq!(u.kind, ChangeKind::Untracked);
    assert_eq!(u.additions, Some(3));
    assert!(file(&d, "untracked.bin").binary);

    let diff = repo
        .file_diff(&DiffTarget::Uncommitted, "untracked.txt", 3)
        .unwrap();
    assert_eq!(diff.hunks[0].new_lines, 3);
    assert_eq!(
        diff.hunks[0].lines.last().unwrap().kind,
        DiffLineKind::NoNewline
    );
    let diff = repo.file_diff(&DiffTarget::Uncommitted, "keep", 3).unwrap();
    assert_eq!(diff.hunks.len(), 1);
    let diff = repo.file_diff(&DiffTarget::Uncommitted, "f", 3).unwrap();
    assert!(!diff.hunks.is_empty(), "conflicted file shows markers");
    // Unchanged tracked file: empty diff, not "everything added".
    r.git(&["merge", "--abort"]);
    let diff = repo.file_diff(&DiffTarget::Uncommitted, "f", 3).unwrap();
    assert!(diff.hunks.is_empty());
}

#[test]
fn uncommitted_in_unborn_repo() {
    let r = TestRepo::new();
    r.write("staged", "s\n");
    r.git(&["add", "staged"]);
    r.write("new", "n\n");
    let d = r.open().details(&DiffTarget::Uncommitted).unwrap();
    assert_eq!(file(&d, "staged").kind, ChangeKind::Added);
    assert_eq!(file(&d, "new").kind, ChangeKind::Untracked);
}

#[test]
fn commit_to_working_tree() {
    let r = TestRepo::new();
    let a = r.commit_file("f", "1\n", "a");
    r.commit_file("f", "2\n", "b");
    r.write("f", "3\n");
    r.write("u", "u\n");
    let t = DiffTarget::CommitToWorkingTree(a);
    let d = r.open().details(&t).unwrap();
    assert_eq!(file(&d, "f").kind, ChangeKind::Modified);
    assert_eq!(file(&d, "u").kind, ChangeKind::Untracked);
    let diff = r.open().file_diff(&t, "f", 3).unwrap();
    assert_eq!(diff.hunks[0].lines[0].text, "1");
    assert_eq!(diff.hunks[0].lines[1].text, "3");
}

#[test]
fn stash_with_untracked() {
    let r = TestRepo::new();
    r.commit_file("f", "1\n", "a");
    r.write("f", "2\n");
    r.write("u.txt", "untracked\n");
    r.git(&["stash", "push", "-q", "-u", "-m", "msg"]);
    let s = r.snapshot().stashes.remove(0);
    let t = DiffTarget::Stash {
        id: s.id.clone(),
        base: s.base.clone(),
        untracked: s.untracked.clone(),
    };
    let repo = r.open();
    let d = repo.details(&t).unwrap();
    assert!(d.message.contains("msg"));
    assert_eq!(file(&d, "f").kind, ChangeKind::Modified);
    let u = file(&d, "u.txt");
    assert_eq!(u.kind, ChangeKind::Untracked);
    assert_eq!(u.additions, Some(1));
    let diff = repo.file_diff(&t, "u.txt", 3).unwrap();
    assert_eq!(diff.hunks[0].lines[0].text, "untracked");
    let diff = repo.file_diff(&t, "f", 3).unwrap();
    assert_eq!(diff.hunks[0].lines.len(), 2);
}

#[test]
fn submodule_pointer_change_is_flagged() {
    let r = TestRepo::new();
    let lib = TestRepo::at(&r.path.parent().unwrap().join("lib"));
    std::fs::create_dir_all(&lib.path).unwrap();
    lib.git(&["init", "-q", "-b", "main"]);
    lib.commit_file("l", "1\n", "lib");
    r.git(&["submodule", "add", "-q", "../lib", "sub"]);
    let id = r.commit("add sub");
    let d = r.open().details(&DiffTarget::Commit(id.clone())).unwrap();
    let f = file(&d, "sub");
    assert!(f.submodule);
    assert!(!f.binary);
    let diff = r
        .open()
        .file_diff(&DiffTarget::Commit(id), "sub", 3)
        .unwrap();
    assert!(diff.hunks[0].lines[0].text.starts_with("Subproject commit"));
}

#[test]
fn special_paths() {
    let r = TestRepo::new();
    let name = if cfg!(windows) {
        "dir with space/ünï cödé[x].txt" // `*` isn't allowed in file names
    } else {
        "dir with space/ünï cödé*[x].txt"
    };
    r.write(name, "a\r\nb\r\n");
    r.git(&["add", "."]);
    let id = r.commit("special");
    let repo = r.open();
    let d = repo.details(&DiffTarget::Commit(id.clone())).unwrap();
    assert_eq!(d.files[0].path, name);
    let diff = repo
        .file_diff(&DiffTarget::Commit(id.clone()), name, 3)
        .unwrap();
    // CRLF stripped from line text.
    assert_eq!(diff.hunks[0].lines[0].text, "a");
    assert_eq!(repo.file_contents(Some(&id), name).unwrap(), b"a\r\nb\r\n");
    assert_eq!(repo.file_contents(None, name).unwrap(), b"a\r\nb\r\n");
}
