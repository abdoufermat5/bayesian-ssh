//! Programs whose risk needs more than the rule table: they look inside scripts
//! (`sed`, `awk`), walk expressions (`find`), or have option grammars of their own.

mod awk;
mod find;
mod sed;
mod transfer;

pub use find::find_exec_commands;

use crate::services::ai::types::RiskTag;

use super::rules::{Arg, Class};

pub type SpecialFn = fn(&str, &[Arg]) -> Class;

pub fn lookup(prog: &str) -> Option<SpecialFn> {
    Some(match prog {
        "sed" => sed::sed,
        "awk" | "gawk" | "mawk" | "nawk" => awk::awk,
        "find" => find::find,
        "curl" => transfer::curl,
        "wget" => transfer::wget,
        "rsync" => transfer::rsync,
        "tar" | "bsdtar" => transfer::tar,
        "date" => date,
        "tee" => tee,
        "top" => top,
        "service" => service,
        "ifconfig" => ifconfig,
        "kill" => kill,
        "rm" | "rmdir" | "unlink" | "shred" | "srm" | "dd" | "wipefs" | "lvremove" | "vgremove"
        | "pvremove" | "lvreduce" | "vgreduce" | "pkill" | "killall" | "skill" | "reboot"
        | "shutdown" | "halt" | "poweroff" | "init" | "telinit" | "resize2fs" | "lvresize"
        | "tune2fs" | "cryptsetup" => destructive,
        "cp" | "mv" | "touch" | "mkdir" | "mkfifo" | "mknod" | "install" | "ln" | "chmod"
        | "chown" | "chgrp" | "truncate" | "rename" | "patch" | "mktemp" | "split" | "csplit"
        | "fallocate" | "logger" | "lvcreate" | "vgcreate" | "pvcreate" | "lvextend"
        | "vgextend" | "xfs_growfs" | "losetup" | "e2label" | "sponge" | "ssh-copy-id" | "scp"
        | "sftp" => write,
        "ping" | "ping6" | "traceroute" | "traceroute6" | "tracepath" | "mtr" | "dig"
        | "nslookup" | "host" | "whois" | "nmap" | "iperf" | "iperf3" | "fping" | "hping3"
        | "arping" | "ssh-keyscan" => network,
        "nc" | "ncat" | "netcat" | "socat" | "telnet" | "ftp" | "lftp" | "tftp" | "ssh" => exfil,
        _ => return None,
    })
}

fn is_prefix_of(name: &str, full: &str) -> bool {
    name.len() >= 3 && full.starts_with(name)
}

fn positional_count(args: &[Arg]) -> usize {
    args.iter().filter(|a| !a.text.starts_with('-')).count()
}

// ---------------------------------------------------------------- simple tag sets

fn destructive(prog: &str, _: &[Arg]) -> Class {
    Class::new(prog, &[RiskTag::Destructive])
}

fn write(prog: &str, _: &[Arg]) -> Class {
    match prog {
        "scp" | "sftp" | "ssh-copy-id" => Class::new(
            prog,
            &[RiskTag::Write, RiskTag::Network, RiskTag::ExfilRisk],
        ),
        _ => Class::new(prog, &[RiskTag::Write]),
    }
}

fn network(prog: &str, _: &[Arg]) -> Class {
    Class::new(prog, &[RiskTag::Network])
}

fn exfil(prog: &str, _: &[Arg]) -> Class {
    Class::new(prog, &[RiskTag::Network, RiskTag::ExfilRisk])
}

// ---------------------------------------------------------------- small ones

fn kill(prog: &str, args: &[Arg]) -> Class {
    if args.iter().any(|a| {
        matches!(
            a.text.as_str(),
            "-l" | "-L" | "--list" | "--table" | "-0" | "-s0"
        )
    }) {
        return Class::new("kill -l/-0", &[RiskTag::Read]);
    }
    Class::new(prog, &[RiskTag::Destructive])
}

fn tee(prog: &str, args: &[Arg]) -> Class {
    let files: Vec<&Arg> = args
        .iter()
        .filter(|a| !a.text.starts_with('-') && a.text != "/dev/null")
        .collect();
    if files.is_empty() {
        Class::new("tee (stdout only)", &[RiskTag::Read])
    } else {
        Class::new(prog, &[RiskTag::Write])
    }
}

fn top(prog: &str, args: &[Arg]) -> Class {
    if args
        .iter()
        .any(|a| a.text.starts_with('-') && !a.text.starts_with("--") && a.text.contains('b'))
    {
        Class::new("top -b", &[RiskTag::Read])
    } else {
        Class::unknown(prog, "top without -b is interactive")
    }
}

fn service(prog: &str, args: &[Arg]) -> Class {
    if args.len() == 1 && args[0].text == "--status-all" {
        return Class::new("service --status-all", &[RiskTag::Read]);
    }
    if args.iter().any(|a| a.text.starts_with('-')) || args.len() != 2 {
        return Class::unknown(prog, "service: unrecognized arguments");
    }
    match args[1].text.as_str() {
        "status" => Class::new("service status", &[RiskTag::Read]),
        "start" | "stop" | "restart" | "reload" | "force-reload" | "try-restart"
        | "condrestart" | "reload-or-restart" => {
            Class::new("service change", &[RiskTag::ServiceChange])
        }
        other => Class::unknown(prog, format!("service: custom action '{other}'")),
    }
}

fn ifconfig(prog: &str, args: &[Arg]) -> Class {
    let flags_ok = args
        .iter()
        .filter(|a| a.text.starts_with('-'))
        .all(|a| matches!(a.text.as_str(), "-a" | "-s" | "-v"));
    if flags_ok && positional_count(args) <= 1 {
        Class::new("ifconfig (show)", &[RiskTag::Read])
    } else {
        Class::new(prog, &[RiskTag::ServiceChange])
    }
}

fn date(prog: &str, args: &[Arg]) -> Class {
    let mut i = 0;
    while i < args.len() {
        let t = args[i].text.as_str();
        if matches!(t, "-d" | "-r" | "-f" | "--date" | "--reference" | "--file") {
            i += 2;
            continue;
        }
        if t == "-s"
            || t.starts_with("--set")
            || (t.starts_with('-') && !t.starts_with("--") && t[1..].contains('s'))
        {
            return Class::new("date (set)", &[RiskTag::ServiceChange]);
        }
        if !t.starts_with('-') && !t.starts_with('+') {
            return Class::new("date (set)", &[RiskTag::ServiceChange]);
        }
        i += 1;
    }
    Class::new(prog, &[RiskTag::Read])
}
