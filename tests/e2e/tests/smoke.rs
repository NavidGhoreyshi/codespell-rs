//! Replay `tests/e2e/cases/*` against the built binary.
//!
//! Every case is a directory:
//!
//! ```text
//! cmd                 the command line, shlex-split  (required)
//! files/              input tree copied into the working directory
//! stdin               bytes fed on stdin
//! env                 KEY=VALUE lines
//! expected/stdout     captured from codespell 2.4.3
//! expected/stderr
//! expected/exit
//! expected/files/     files whose content differs from files/ after the run
//! known-divergence    reason, for cases that intentionally differ
//! skip                reason, for cases the oracle cannot run
//! ```
//!
//! Expected output is produced by `scripts/diff_oracle.py --emit`, never by
//! hand, so the suite cannot drift from the oracle.
//!
//! The binary is invoked through a copy named `codespell`: argparse derives
//! `prog` from `argv[0]`, so the name is part of the observed output.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn binary() -> PathBuf {
    if let Ok(p) = std::env::var("CODESPELL_BIN") {
        let p = PathBuf::from(p);
        assert!(p.exists(), "CODESPELL_BIN does not exist: {}", p.display());
        return p;
    }
    for profile in ["release", "debug"] {
        let candidate = workspace_root()
            .join("target")
            .join(profile)
            .join(exe_name("codespell-rs"));
        if candidate.exists() {
            return candidate;
        }
    }
    panic!("no codespell-rs binary found; run `cargo build` first or set CODESPELL_BIN");
}

fn exe_name(stem: &str) -> String {
    if cfg!(windows) {
        format!("{stem}.exe")
    } else {
        stem.to_string()
    }
}

fn cases_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("cases")
}

/// POSIX shlex splitting, enough for the case files.
fn shlex(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                in_word = true;
                for ch in chars.by_ref() {
                    if ch == '\'' {
                        break;
                    }
                    cur.push(ch);
                }
            }
            '"' => {
                in_word = true;
                for ch in chars.by_ref() {
                    if ch == '"' {
                        break;
                    }
                    cur.push(ch);
                }
            }
            '\\' => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                    in_word = true;
                }
            }
            c if c.is_whitespace() => {
                if in_word {
                    out.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            c => {
                cur.push(c);
                in_word = true;
            }
        }
    }
    if in_word {
        out.push(cur);
    }
    out
}

fn copy_tree(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    for entry in std::fs::read_dir(src).unwrap().flatten() {
        let from = entry.path();
        let to = dst.join(entry.file_name());
        let md = std::fs::symlink_metadata(&from).unwrap();
        if md.file_type().is_symlink() {
            let target = std::fs::read_link(&from).unwrap();
            #[cfg(unix)]
            std::os::unix::fs::symlink(&target, &to).unwrap();
            #[cfg(windows)]
            {
                let _ = target;
                std::fs::copy(&from, &to).unwrap();
            }
        } else if md.is_dir() {
            copy_tree(&from, &to);
        } else {
            std::fs::copy(&from, &to).unwrap();
            // Preserve the mode so `-w` permission tests see the real thing.
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = md.permissions().mode();
                let _ = std::fs::set_permissions(&to, std::fs::Permissions::from_mode(mode));
            }
        }
    }
}

fn snapshot(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, base: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        let Ok(rd) = std::fs::read_dir(base) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(md) = std::fs::symlink_metadata(&p) else {
                continue;
            };
            if md.file_type().is_symlink() {
                let target = std::fs::read_link(&p).unwrap();
                out.insert(
                    p.strip_prefix(root).unwrap().to_string_lossy().into_owned(),
                    format!("symlink:{}", target.display()).into_bytes(),
                );
            } else if md.is_dir() {
                walk(root, &p, out);
            } else {
                out.insert(
                    p.strip_prefix(root).unwrap().to_string_lossy().into_owned(),
                    std::fs::read(&p).unwrap(),
                );
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

struct Case {
    name: String,
    dir: PathBuf,
}

fn discover_cases() -> Vec<Case> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(cases_dir()) else {
        return out;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            out.push(Case {
                name: e.file_name().to_string_lossy().into_owned(),
                dir: p,
            });
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

fn normalise(bytes: &[u8], work: &Path) -> Vec<u8> {
    let needle = work.to_string_lossy();
    let text = String::from_utf8_lossy(bytes)
        .replace(needle.as_ref(), "@CWD@")
        .replace("\r\n", "\n");
    // Windows prints `codespell.exe` and backslash paths; the snapshots are
    // generated on Linux, so compare the platform's output in POSIX spelling.
    // Only rewrite path-shaped lines: config errors quote literal `\r\n`.
    #[cfg(windows)]
    let text = {
        let text = text.replace("codespell.exe", "codespell");
        let mut out = String::with_capacity(text.len());
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                out.push('\n');
            }
            if line.starts_with(".\\") || line.starts_with("@CWD@\\") {
                out.push_str(&line.replace('\\', "/"));
            } else {
                out.push_str(line);
            }
        }
        out
    };
    text.into_bytes()
}

/// Snapshot every regular file under `root` as (relative path, bytes).
#[test]
#[allow(clippy::too_many_lines)] // one case per directory, driven from a table
fn e2e_cases_match_the_oracle() {
    let cases = discover_cases();
    assert!(!cases.is_empty(), "no e2e cases found");

    let bin = binary();
    let mut failures: Vec<String> = Vec::new();
    let mut ran = 0usize;

    for case in &cases {
        let skip = case.dir.join("skip");
        if skip.exists() {
            let reason = std::fs::read_to_string(&skip).unwrap_or_default();
            eprintln!("skip {}: {}", case.name, reason.trim());
            continue;
        }
        // Windows checkout/CI cannot create directory symlinks without
        // developer mode or admin rights; the case is exercised on Unix.
        if cfg!(windows) && case.dir.join("skip-windows").exists() {
            let reason = std::fs::read_to_string(case.dir.join("skip-windows")).unwrap_or_default();
            eprintln!("skip {} on windows: {}", case.name, reason.trim());
            continue;
        }
        // `no-oracle`: the oracle cannot run this (port extension). The
        // expectations are hand-written, so the case still runs here.
        if let Ok(why) = std::fs::read_to_string(case.dir.join("no-oracle")) {
            eprintln!(
                "note {}: hand-written expectation ({})",
                case.name,
                why.lines().next().unwrap_or("").trim()
            );
        }
        let wanted = if case.dir.join("known-divergence").exists() {
            CaseExpectation::Recorded
        } else {
            CaseExpectation::Strict
        };

        let tmp = tempdir(&case.name);
        let work = tmp.join("work");
        std::fs::create_dir_all(&work).unwrap();
        if case.dir.join("files").exists() {
            copy_tree(&case.dir.join("files"), &work);
        }
        // A copy of the binary under the oracle's name, so `prog` matches.
        let progdir = tmp.join("bin");
        std::fs::create_dir_all(&progdir).unwrap();
        let prog = progdir.join(exe_name("codespell"));
        std::fs::copy(&bin, &prog).unwrap();
        // On Windows, invoking the extensionless path still resolves the
        // adjacent `codespell.exe`, but leaves `.exe` out of argv[0]; argparse
        // therefore wraps usage lines exactly as it does on Unix.
        let invoked = if cfg!(windows) {
            prog.with_extension("")
        } else {
            prog.clone()
        };

        let cmd = std::fs::read_to_string(case.dir.join("cmd")).unwrap();
        let args = shlex(cmd.trim());

        let mut command = Command::new(&invoked);
        command
            .args(&args)
            .current_dir(&work)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .stdin(Stdio::piped())
            .env("TERM", "dumb")
            .env_remove("COLUMNS")
            .env_remove("CODESPELL_BIN");
        if let Ok(envfile) = std::fs::read_to_string(case.dir.join("env")) {
            for line in envfile.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                if let Some((k, v)) = line.split_once('=') {
                    command.env(k, v);
                }
            }
        }
        let stdin = std::fs::read(case.dir.join("stdin")).unwrap_or_default();
        let mut child = command.spawn().expect("spawn");
        {
            use std::io::Write;
            let mut si = child.stdin.take().unwrap();
            let _ = si.write_all(&stdin);
        }
        let out = child.wait_with_output().unwrap();

        let exp = case.dir.join("expected");
        let want_exit: i32 = std::fs::read_to_string(exp.join("exit"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let want_stdout = normalise(
            &std::fs::read(exp.join("stdout")).unwrap_or_default(),
            &work,
        );
        let want_stderr = normalise(
            &std::fs::read(exp.join("stderr")).unwrap_or_default(),
            &work,
        );
        let got_stdout = normalise(&out.stdout, &work);
        let got_stderr = normalise(&out.stderr, &work);

        let mut case_failures = Vec::new();
        if out.status.code() != Some(want_exit) {
            case_failures.push(format!(
                "exit: got {:?} want {want_exit}",
                out.status.code()
            ));
        }
        if got_stdout != want_stdout {
            case_failures.push(format!(
                "stdout:\n  got:  {}\n  want: {}",
                String::from_utf8_lossy(&got_stdout).replace('\n', "\\n"),
                String::from_utf8_lossy(&want_stdout).replace('\n', "\\n")
            ));
        }
        if got_stderr != want_stderr {
            case_failures.push(format!(
                "stderr:\n  got:  {}\n  want: {}",
                String::from_utf8_lossy(&got_stderr).replace('\n', "\\n"),
                String::from_utf8_lossy(&want_stderr).replace('\n', "\\n")
            ));
        }

        // Files: whatever `expected/files` lists must match exactly, and every
        // other file must be untouched relative to the fixture.
        let before = if case.dir.join("files").exists() {
            snapshot(&case.dir.join("files"))
        } else {
            BTreeMap::new()
        };
        let after = snapshot(&work);
        let mut expected_files = BTreeMap::new();
        if exp.join("files").exists() {
            expected_files = snapshot(&exp.join("files"));
        }
        for (rel, want) in &expected_files {
            match after.get(rel) {
                None => case_failures.push(format!("file {rel} missing after run")),
                Some(got) if got != want => case_failures.push(format!(
                    "file {rel}: got {:?} want {:?}",
                    String::from_utf8_lossy(got),
                    String::from_utf8_lossy(want)
                )),
                _ => {}
            }
        }
        for (rel, got) in &after {
            if expected_files.contains_key(rel) {
                continue;
            }
            match before.get(rel) {
                Some(b) if b == got => {}
                None => case_failures.push(format!("unexpected new file {rel}")),
                Some(_) => case_failures.push(format!("file {rel} was modified but not expected")),
            }
        }
        for rel in before.keys() {
            if !after.contains_key(rel) {
                case_failures.push(format!("file {rel} was deleted"));
            }
        }

        ran += 1;
        if !case_failures.is_empty() {
            if matches!(wanted, CaseExpectation::Recorded) {
                eprintln!(
                    "known-divergence {}: {}",
                    case.name,
                    case_failures.join("; ")
                );
            } else {
                failures.push(format!("{}:\n  {}", case.name, case_failures.join("\n  ")));
            }
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }

    assert!(ran > 0, "no cases ran");
    assert!(
        failures.is_empty(),
        "{} of {} e2e cases failed:\n\n{}",
        failures.len(),
        ran,
        failures.join("\n\n")
    );
}

enum CaseExpectation {
    Strict,
    Recorded,
}

fn tempdir(name: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!(
        "codespell-e2e-{}-{}-{}",
        std::process::id(),
        name,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .subsec_nanos()
    ));
    std::fs::create_dir_all(&base).unwrap();
    base
}
