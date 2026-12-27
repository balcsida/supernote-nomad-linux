// SPDX-License-Identifier: Apache-2.0
//! Which notebook or document was opened last: `last.txt` in the state folder holds its path
//! and nothing else. `notes` and `reader` write it when they have opened one; `home` reads it
//! when the tablet starts and opens that one again, unless Settings says not to. It names a
//! file of the person's: it stays in that folder, and no program prints it.

use std::{
    ffi::OsString,
    fs, io,
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};

/// Keeps `file` as the last one opened, in the state folder `state`. Written under another
/// name and swapped in whole, so a restart in the middle leaves the one before.
// shortcut: not forced onto the storage before the swap, so a power cut in the seconds after
// may leave the one before (never a half); sync the file first if that is ever seen to matter.
pub fn keep(state: &Path, file: &Path) -> io::Result<()> {
    fs::create_dir_all(state)?;
    let part = state.join("last.part");
    fs::write(&part, file.as_os_str().as_bytes())?;
    fs::rename(part, state.join("last.txt"))
}

/// The file kept last, if there is one. It may be gone by now.
pub fn kept(state: &Path) -> Option<PathBuf> {
    let path = fs::read(state.join("last.txt")).ok().filter(|path| !path.is_empty())?;
    Some(OsString::from_vec(path).into())
}

#[test]
fn the_last_one_opened_is_kept_whole() {
    let state = std::env::temp_dir().join(format!("ui-last-{}", std::process::id()));
    let _ = fs::remove_dir_all(&state);
    assert_eq!(kept(&state), None);
    // Any name a file can have, a line break in it too; the one before is gone.
    let (plan, bread) = (Path::new("/files/Note/Garden plan.notes"), Path::new("/files/Document/Bread\nand butter.pdf"));
    keep(&state, plan).unwrap();
    assert_eq!(kept(&state).as_deref(), Some(plan));
    keep(&state, bread).unwrap();
    assert_eq!(kept(&state).as_deref(), Some(bread));
    // One file, and nothing else left lying in the folder.
    assert_eq!(fs::read_dir(&state).unwrap().count(), 1);
    // The power went in the middle of writing: the half lies under the other name, and the one before holds.
    fs::write(state.join("last.part"), "/files/Note/Gard").unwrap();
    assert_eq!(kept(&state).as_deref(), Some(bread));
    // The next one written takes the half's place.
    keep(&state, plan).unwrap();
    assert_eq!((kept(&state).as_deref(), fs::read_dir(&state).unwrap().count()), (Some(plan), 1));
    // A file with nothing in it names nothing.
    fs::write(state.join("last.txt"), "").unwrap();
    assert_eq!(kept(&state), None);
    fs::remove_dir_all(&state).unwrap();
}
