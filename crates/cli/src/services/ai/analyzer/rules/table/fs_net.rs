//! Rule table entries for filesystem, network, diagnostic, and utility commands.

use super::super::globals::{IP_GLOBALS, NO_GLOBALS};
use super::super::types::Rule;

pub(super) const RULES: &[Rule] = &[
    rule!(
        ["ip"],
        IP_GLOBALS,
        [
            case!("netns exec", [Unknown], sub: &["netns exec|e|attach"]),
            case!("addr show", [Read], sub: &[
                "addr|address|a|ad|addres|addresses show|list|lst|ls|l",
                "addr|address|a|ad|addres|addresses $",
                "route|r|ro|rou|rout show|list|lst|ls|get|l",
                "route|r|ro|rou|rout $",
                "link|l|li|lin show|list|lst|ls|xstats|l",
                "link|l|li|lin $",
                "neigh|neighbour|neighbor|n|ne show|list|lst|ls|get|l",
                "neigh|neighbour|neighbor|n|ne $",
                "rule|ru show|list|lst|ls",
                "rule|ru $",
                "netns list|ls|identify|pids|list-id",
                "netns $",
                "tunnel show|list|lst|ls",
                "maddr show|list|ls",
                "mroute show|list|ls",
                "tcp_metrics show|list|ls",
                "vrf show|list|ls|identify|pids",
                "monitor",
                "help",
            ]),
            case!("network change", [ServiceChange], sub: &["addr|address|a|route|r|link|l|neigh|neighbour|neighbor|n|rule|ru|netns|tunnel|maddr|mroute|vrf|tuntap|xfrm|l2tp|fou|macsec|token|tcp_metrics|ntable|nexthop|mptcp|sr|ioam *"]),
        ]
    ),
    rule!(
        ["ss"],
        NO_GLOBALS,
        [
            case!("read", [Read], lacks: &["-K", "--kill"]),
            case!("kill sockets", [Destructive])
        ]
    ),
    rule!(
        ["dmesg"],
        NO_GLOBALS,
        [
            case!("read", [Read], lacks: &["-c", "-C", "--clear", "--read-clear", "-n", "--console-level", "-D", "--console-off", "-E", "--console-on"])
        ]
    ),
    rule!(
        ["hostname"],
        NO_GLOBALS,
        [
            case!("read", [Read], lacks: &["-F", "--file", "-b", "--boot"], max_pos: Some(0)),
            case!("set", [ServiceChange])
        ]
    ),
    rule!(
        ["sort"],
        NO_GLOBALS,
        [
            case!("runs a program", [Unknown], has: &["--compress-program"]),
            case!("read", [Read], lacks: &["-o", "--output"]),
            case!("output", [Write])
        ]
    ),
    rule!(
        ["uniq", "xxd"],
        NO_GLOBALS,
        [case!("read", [Read], max_pos: Some(1))]
    ),
    rule!(
        ["shuf"],
        NO_GLOBALS,
        [
            case!("read", [Read], lacks: &["-o", "--output", "--random-source"]),
            case!("output", [Write])
        ]
    ),
    rule!(
        ["sar", "sadf"],
        NO_GLOBALS,
        [
            case!("read", [Read], lacks: &["-o"]),
            case!("output", [Write])
        ]
    ),
    rule!(
        ["yq"],
        NO_GLOBALS,
        [
            case!("read", [Read], lacks: &["-i", "--inplace"]),
            case!("in place", [Write])
        ]
    ),
    rule!(
        ["fuser"],
        NO_GLOBALS,
        [case!("read", [Read], lacks: &["-k", "--kill"])]
    ),
    rule!(
        ["arp"],
        NO_GLOBALS,
        [case!("read", [Read], lacks: &["-s", "--set", "-d", "--delete", "-f", "--file"])]
    ),
    rule!(
        ["route"],
        NO_GLOBALS,
        [
            case!("read", [Read], max_pos: Some(0)),
            case!("change", [ServiceChange])
        ]
    ),
    rule!(
        ["ethtool"],
        NO_GLOBALS,
        [
            case!("read", [Read], lacks: &["-s", "-K", "-G", "-A", "-C", "-L", "-E", "-f", "-p", "-t", "-W", "-N", "-U", "-F", "--change", "--offload", "--set-ring", "--pause", "--coalesce", "--set-channels", "--set-eeprom", "--flash", "--identify", "--test", "--set-dump", "--config-ntuple", "--config-nfc", "--set-priv-flags", "--set-eee", "--set-fec", "--per-queue"]),
            case!("change", [ServiceChange])
        ]
    ),
    rule!(
        ["smartctl"],
        NO_GLOBALS,
        [
            case!("read", [Read], lacks: &["-s", "--smart", "-t", "--test", "-X", "--abort", "-S", "--saveauto", "-o", "--offlineauto", "--set", "-C", "--captive"]),
            case!("change", [Write])
        ]
    ),
    rule!(
        ["dmidecode"],
        NO_GLOBALS,
        [case!("read", [Read], lacks: &["--dump-file", "--from-dump"])]
    ),
    rule!(
        ["nvidia-smi"],
        NO_GLOBALS,
        [
            case!("read", [Read], lacks: &["-pm", "-r", "--gpu-reset", "-pl", "--power-limit", "-ac", "-rac", "-lgc", "-rgc", "-mig", "-c", "-e", "-acp", "-am", "-fdm", "-lmc", "-rmc"]),
            case!("change", [ServiceChange])
        ]
    ),
    rule!(
        ["mdadm"],
        NO_GLOBALS,
        [
            case!("read", [Read], has: &["--detail", "-D", "--examine", "-E", "--query", "-Q", "--detail-platform", "--version", "-V"], lacks: &["--stop", "-S", "--create", "-C", "--assemble", "-A", "--manage", "--add", "-a", "--remove", "-r", "--fail", "-f", "--grow", "-G", "--zero-superblock"]),
            case!("change", [Destructive])
        ]
    ),
    rule!(
        ["fdisk", "sfdisk", "gdisk", "sgdisk", "parted", "cfdisk"],
        NO_GLOBALS,
        [
            case!("list", [Read], has: &["-l", "--list", "-s", "--show-size", "-d", "--dump", "-p", "--print", "-P", "--list-free", "--json", "-J"], lacks: &["--delete", "-n", "-N", "--new", "--delete-all", "-o", "-Z", "--zap-all", "--backup", "--restore", "-O", "--load-backup"]),
            case!("partition", [Destructive]),
        ]
    ),
    rule!(
        ["mount"],
        NO_GLOBALS,
        [
            case!("read", [Read], max_pos: Some(0), lacks: &["-a", "--all"]),
            case!("mount", [ServiceChange])
        ]
    ),
    rule!(
        ["swapon"],
        NO_GLOBALS,
        [
            case!("read", [Read], has: &["--show", "-s", "--summary"]),
            case!("swap", [ServiceChange])
        ]
    ),
    rule!(
        ["umount", "swapoff", "modprobe", "insmod", "rmmod", "depmod"],
        NO_GLOBALS,
        [case!("system change", [ServiceChange])]
    ),
    rule!(
        ["sysctl"],
        NO_GLOBALS,
        [
            case!("read", [Read], lacks: &["-w", "--write", "-p", "--load", "--system", "-f", "*=*"]),
            case!("write", [ServiceChange])
        ]
    ),
    rule!(
        ["ldconfig"],
        NO_GLOBALS,
        [
            case!("read", [Read], has: &["-p", "--print-cache"]),
            case!("rebuild", [Write])
        ]
    ),
    rule!(
        ["update-alternatives"],
        NO_GLOBALS,
        [
            case!("read", [Read], has: &["--display", "--list", "--get-selections", "--query"]),
            case!("change", [Write])
        ]
    ),
    rule!(
        ["logrotate"],
        NO_GLOBALS,
        [
            case!("debug", [Read], has: &["-d", "--debug"]),
            case!("rotate", [Write, ServiceChange])
        ]
    ),
    rule!(["dpkg-query"], NO_GLOBALS, [case!("read", [Read])]),
    rule!(
        ["openssl"],
        NO_GLOBALS,
        [
            case!("s_client", [Network], sub: &["s_client|s_time|ocsp|ciphers-no"]),
            case!("read", [Read], sub: &["x509|crl|verify|version|asn1parse|dgst|rand|ciphers|list|errstr|prime|speed|storeutl|pkey|rsa|ec|pkcs12|pkcs7|req|sha256|sha1|md5"], lacks: &["-out", "-keyout", "-sign", "-signkey", "-CAcreateserial", "-writerand", "-new", "-newkey", "-genkey", "-CA", "-CAkey", "-set_serial", "-x509", "-gen"]),
            case!("write", [Write], sub: &["genrsa|genpkey|gendsa|ecparam|req|ca|enc|rsautl|pkeyutl|smime|cms|passwd|dhparam|x509|crl|pkcs12|rsa|ec|pkey|dgst|rand|spkac|ts|srp"]),
        ]
    ),
    rule!(
        ["ssh-keygen"],
        NO_GLOBALS,
        [
            case!("read", [Read], has: &["-l", "-F", "-B"], lacks: &["-R", "-r", "-t", "-N", "-p", "-y", "-e", "-i", "-s", "-f?"]),
            case!("generate", [Write]),
        ]
    ),
    rule!(
        ["tcpdump", "tshark", "dumpcap"],
        NO_GLOBALS,
        [
            case!("capture write", [Network, Write], has: &["-w", "--write", "-W", "-C", "-G", "-z"]),
            case!("capture", [Network]),
        ]
    ),
    rule!(
        [
            "useradd",
            "groupadd",
            "usermod",
            "groupmod",
            "chage",
            "chsh",
            "chfn",
            "gpasswd",
            "newusers",
            "adduser",
            "addgroup",
            "passwd",
            "chpasswd",
            "setcap",
            "vipw",
            "vigr",
            "pwconv",
            "grpconv",
            "chattr",
            "setfacl",
            "setsebool",
            "semanage",
            "chcon",
            "restorecon",
            "setenforce"
        ],
        NO_GLOBALS,
        [case!("account change", [Write, Privilege])]
    ),
    rule!(
        [
            "gzip", "bzip2", "xz", "zstd", "lz4", "gunzip", "bunzip2", "unxz", "unzstd", "unlz4",
            "pigz", "pbzip2", "pxz"
        ],
        NO_GLOBALS,
        [
            case!("to stdout", [Read], has: &["-c", "-l", "-t", "--stdout", "--to-stdout", "--list", "--test"]),
            case!("in place", [Write]),
        ]
    ),
    rule!(
        ["unzip", "zipinfo"],
        NO_GLOBALS,
        [
            case!("list", [Read], has: &["-l", "-t", "-p", "-Z", "-v", "-z"], lacks: &["-d", "-o"]),
            case!("extract", [Write]),
        ]
    ),
    rule!(
        ["7z", "7za", "7zr"],
        NO_GLOBALS,
        [
            case!("list", [Read], sub: &["l|t|i"], lacks: &["-o*"]),
            case!("change", [Write]),
        ]
    ),
    rule!(
        ["zip", "unzipsfx", "zipcloak", "zipnote", "zipsplit"],
        NO_GLOBALS,
        [case!("write", [Write])]
    ),
    // Programs that look read-only but can run a command or write a file through an option.
    rule!(
        ["less"],
        NO_GLOBALS,
        [
            case!("read", [Read], lacks: &["+*", "-k", "--lesskey-file", "-o", "--log-file", "-O", "--LOG-FILE"])
        ]
    ),
    rule!(
        ["man"],
        NO_GLOBALS,
        [
            case!("read", [Read], lacks: &["-P", "--pager", "-H", "--html", "-B", "--browser", "-C", "--config-file", "-T", "-t", "-Z", "-z", "-K", "--global-apropos"])
        ]
    ),
    rule!(
        ["rg"],
        NO_GLOBALS,
        [case!("read", [Read], lacks: &["--pre", "--hostname-bin"])]
    ),
    rule!(
        ["ag", "ack"],
        NO_GLOBALS,
        [case!("read", [Read], lacks: &["--pager", "--output-file"])]
    ),
    rule!(
        ["tree"],
        NO_GLOBALS,
        [case!("read", [Read], lacks: &["-o"])]
    ),
    rule!(
        ["xmllint"],
        NO_GLOBALS,
        [case!("read", [Read], lacks: &["--output", "-o", "--save"])]
    ),
    rule!(
        ["sensors"],
        NO_GLOBALS,
        [case!("read", [Read], lacks: &["-s", "--set"])]
    ),
    rule!(
        ["iptables-save", "ip6tables-save"],
        NO_GLOBALS,
        [case!("read", [Read], lacks: &["-f", "--file"])]
    ),
    rule!(
        ["file"],
        NO_GLOBALS,
        [case!("read", [Read], lacks: &["-C", "--compile"])]
    ),
];
