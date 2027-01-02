// SPDX-License-Identifier: Apache-2.0
//! What a person marks in a notebook or a document, handed to the planner: as something to do,
//! or as a digest to keep. The planner keeps it with the way back to where it is from.
//! It does so by `planner add` (see the program), so that its files have one writer who knows them.

use std::{
    ffi::OsStr,
    io::{self, Write},
    path::PathBuf,
    process::{Command, Stdio},
};

/// What was marked.
#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Text(String),
    /// A picture: its width and height, and its greys row after row.
    Picture(usize, usize, Vec<u8>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Excerpt {
    /// To the digests; to the to-dos if not.
    pub digest: bool,
    pub what: What,
    /// What the program is started with to come back to it: the file, and where in it.
    pub file: PathBuf,
    pub place: String,
    /// The same for a person: "Garden plan, page 3".
    pub source: String,
    /// The pen's ways in a picture of handwriting, for the planner to read: `x:y x:y/x:y` in the
    /// picture's pixels. Empty if there are none.
    pub ink: String,
}

impl Excerpt {
    /// Hands it to the planner and waits until it is kept, which is a moment. Says what to
    /// tell the person.
    pub fn keep(&self) -> &'static str {
        match self.give("planner".as_ref()) {
            Ok(()) if self.digest => "Added to digests.",
            Ok(()) => "Added to to-dos.",
            Err(problem) => {
                eprintln!("planner: {problem}");
                "It could not be added. The storage may be full."
            }
        }
    }

    fn give(&self, planner: &OsStr) -> io::Result<()> {
        let (form, body) = match &self.what {
            What::Text(text) => ("text", text.clone().into_bytes()),
            What::Picture(w, h, greys) => ("picture", [format!("P5\n{w} {h}\n255\n").as_bytes(), greys, self.ink.as_bytes()].concat()),
        };
        let mut child = Command::new(planner).args(["add", if self.digest { "digest" } else { "todo" }, form]).arg(&self.file).args([&self.place, &self.source]).stdin(Stdio::piped()).spawn()?;
        // Its end of the pipe is closed after this, which is the end of what is given. One that
        // stopped before it read everything says why by itself.
        let given = child.stdin.take().map_or(Ok(()), |mut to| to.write_all(&body));
        let ended = child.wait()?;
        if ended.success() { given } else { Err(io::Error::other(ended.to_string())) }
    }
}

#[test]
fn an_excerpt_is_given_whole() {
    use std::{fs, os::unix::fs::PermissionsExt};
    let folder = std::env::temp_dir().join(format!("ui-plan-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let planner = folder.join("planner");
    fs::write(&planner, format!("#!/bin/sh\nprintf '%s|' \"$@\" > '{0}/asked'\ncat > '{0}/given'\n[ \"$2\" = todo ]\n", folder.display())).unwrap();
    fs::set_permissions(&planner, fs::Permissions::from_mode(0o755)).unwrap();
    let mut excerpt = Excerpt { digest: false, what: What::Picture(600, 500, vec![7; 300_000]), file: "/a/It's here.notes".into(), place: "17 2".into(), source: "It's here, page 3".into(), ink: String::new() };
    excerpt.give(planner.as_os_str()).unwrap();
    assert_eq!(fs::read_to_string(folder.join("asked")).unwrap(), "add|todo|picture|/a/It's here.notes|17 2|It's here, page 3|");
    let given = fs::read(folder.join("given")).unwrap();
    assert!(given.starts_with(b"P5\n600 500\n255\n\x07") && given.len() == 300_015);
    (excerpt.digest, excerpt.what) = (true, What::Text("Words\nand more".into()));
    // This planner fails for a digest.
    assert!(excerpt.give(planner.as_os_str()).is_err());
    assert_eq!(fs::read(folder.join("given")).unwrap(), b"Words\nand more");
    assert!(excerpt.give(folder.join("none").as_os_str()).is_err());
    fs::remove_dir_all(&folder).unwrap();
}
