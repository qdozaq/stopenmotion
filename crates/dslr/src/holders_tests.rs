//! Only processes that a test has started itself are killed: all names in here are made up.

use std::os::unix::process::ExitStatusExt;
use std::process::{Child, Command};

use super::*;

/// A program that waits, under a name of its own.
fn start(name: &str) -> Child {
    let folder = std::env::temp_dir().join(format!("dslr-holders-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let program = folder.join(name);
    let source = folder.join(format!("{name}.c"));
    std::fs::write(
        &source,
        "#include <signal.h>\n#include <unistd.h>\n\
         int main(void) { signal(SIGTERM, SIG_IGN); for (;;) sleep(1); }\n",
    )
    .unwrap();
    let mut compiler = Command::new("cc");
    compiler.arg(&source).arg("-o").arg(&program);
    assert!(compiler.status().unwrap().success());
    Command::new(program).spawn().unwrap()
}

/// Runs it while the process is waited for, as macOS does with its own.
fn free_up(child: &mut Child, user: Option<String>, names: &[&str]) -> Holder {
    std::thread::scope(|scope| {
        let holder = scope.spawn(|| processes::free_up(user.as_deref(), names));
        while !holder.is_finished() {
            let _ = child.try_wait();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        holder.join().unwrap()
    })
}

#[test]
fn a_program_of_the_system_is_killed() {
    let mut child = start("dslrheld1");
    let user = format!("pid {}, dslrheld1", child.id());
    let holder = free_up(&mut child, Some(user), &["dslrheld1"]);
    assert_eq!(holder, Holder::System);
    assert_eq!(child.wait().unwrap().signal(), Some(libc::SIGKILL));
}

#[test]
fn it_is_found_by_its_name_if_macos_does_not_say_who_it_is() {
    let mut child = start("dslrheld2");
    let holder = free_up(&mut child, None, &["dslrheld2"]);
    assert_eq!(holder, Holder::System);
    assert_eq!(child.wait().unwrap().signal(), Some(libc::SIGKILL));
    assert_eq!(processes::free_up(None, &["dslrheld2"]), Holder::Unknown);
}

#[test]
fn other_programs_are_only_named() {
    let mut child = start("dslrheld3-long-name");
    // Not even if macOS shortens the name to one that is on the list.
    let user = format!("pid {}, dslrheld3", child.id());
    let holder = free_up(&mut child, Some(user), &["dslrheld3"]);
    assert_eq!(holder, Holder::App("dslrheld3-long-name".into()));
    assert_eq!(child.try_wait().unwrap(), None);
    child.kill().unwrap();
    child.wait().unwrap();
}

#[test]
fn what_macos_says_is_read() {
    let parse = processes::parse;
    assert_eq!(
        parse("pid 873, ptpcamerad"),
        Some((873, "ptpcamerad".into()))
    );
    assert_eq!(parse("pid 1, launchd"), None);
    assert_eq!(parse("pid -5, x"), None);
    assert_eq!(parse("AppleUserUSBHostHIDDevice"), None);
    assert_eq!(processes::free_up(Some("a driver"), &[]), Holder::Unknown);
}
