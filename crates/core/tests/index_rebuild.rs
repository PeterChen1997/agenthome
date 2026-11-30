//! 索引库版本不符时的处理。背景：一部分会话的原件已被 agent 自己清理，完整内容只剩索引库里这一份，
//! 「删表重建」等于永久丢数据，所以重建前必须先留一份整库备份，备份不成就不能动库。

use agenthome_core::store::Store;
use rusqlite::Connection;
use std::path::{Path, PathBuf};

/// 造一个「旧版本留下的库」：正常建库后塞一行只存在于库里的数据，再把版本号改成 `version`。
fn old_db(path: &Path, version: i32) {
    drop(Store::open(path).unwrap());
    let conn = Connection::open(path).unwrap();
    conn.execute(
        "INSERT INTO meta (key, value) VALUES ('only_copy', '原件已被清理的会话')",
        [],
    )
    .unwrap();
    conn.pragma_update(None, "user_version", version).unwrap();
}

fn only_copy(db: &Path) -> Option<String> {
    let conn = Connection::open(db).unwrap();
    conn.query_row("SELECT value FROM meta WHERE key = 'only_copy'", [], |r| {
        r.get(0)
    })
    .ok()
}

fn user_version(db: &Path) -> i32 {
    Connection::open(db)
        .unwrap()
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap()
}

fn backups(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .map(|rd| rd.map(|e| e.unwrap().path()).collect())
        .unwrap_or_default()
}

#[test]
fn older_version_is_backed_up_before_rebuild() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("index").join("agenthome.db");
    old_db(&db, 3);

    drop(Store::open(&db).unwrap());

    // 重建确实发生了：旧数据不在新库里。
    assert_eq!(only_copy(&db), None);
    // 但旧库整份留在 `<数据目录>/backup/`，文件名带旧版本号，内容和版本号都是重建前的。
    let found = backups(&tmp.path().join("backup"));
    assert_eq!(found.len(), 1, "应恰好留下一份备份: {found:?}");
    let backup = found.first().unwrap();
    let name = backup.file_name().unwrap().to_str().unwrap();
    assert!(
        name.starts_with("agenthome-v3-") && name.ends_with(".db"),
        "{name}"
    );
    assert_eq!(only_copy(backup).as_deref(), Some("原件已被清理的会话"));
    assert_eq!(user_version(backup), 3);

    // 版本已对齐，再打开不重复备份。
    drop(Store::open(&db).unwrap());
    assert_eq!(backups(&tmp.path().join("backup")).len(), 1);
}

#[test]
fn rebuild_is_refused_when_backup_cannot_be_written() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("index").join("agenthome.db");
    old_db(&db, 3);
    // 备份目录的位置被一个普通文件占住，备份写不进去。
    std::fs::write(tmp.path().join("backup"), b"").unwrap();

    let err = Store::open(&db).err().expect("备份失败时不能继续重建");
    assert!(format!("{err:#}").contains("备份"), "{err:#}");
    assert_eq!(only_copy(&db).as_deref(), Some("原件已被清理的会话"));
    assert_eq!(user_version(&db), 3);
}

#[test]
fn newer_version_is_refused_and_left_untouched() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("index").join("agenthome.db");
    old_db(&db, 99);

    // 旧版程序打开新版的库：既不认识里面的数据，也不该把它清掉。
    let err = Store::open(&db).err().expect("库比程序新时应拒绝打开");
    assert!(format!("{err:#}").contains("99"), "{err:#}");
    assert_eq!(only_copy(&db).as_deref(), Some("原件已被清理的会话"));
    assert_eq!(user_version(&db), 99);
    assert!(backups(&tmp.path().join("backup")).is_empty());
}
