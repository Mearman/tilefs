//! `tilefs`: scan a directory tree and report sizes, with versioned JSON output and exit codes.

use clap::{CommandFactory, Parser, Subcommand};
use serde::Serialize;
use std::path::PathBuf;
use std::process::ExitCode;
use tilefs_core::{
    Incremental, Mode, Report, SCHEMA_VERSION, ScanOptions, Scope, Store, diff, native_walker,
    report, scan, scan_incremental, top_dirs, top_files, volume_usage,
};

/// Exit codes are part of the CLI contract.
mod exit {
    pub const OK: u8 = 0;
    pub const FAILURE: u8 = 1;
    /// 2 is clap's usage error.
    pub const UNREADABLE: u8 = 3;
}

#[derive(Parser)]
#[command(
    name = "tilefs",
    version,
    about = "Disk usage that adds up: scan, rank and reconcile against the volume",
    after_help = "Project and releases: https://github.com/Mearman/tilefs"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(clap::Args)]
struct Common {
    /// Directory to scan.
    path: PathBuf,
    /// Print JSON (a stable schema with `schema_version`) instead of text.
    #[arg(long)]
    json: bool,
    /// Enter directories on other filesystems.
    #[arg(long)]
    cross_filesystems: bool,
    /// Worker threads (default: available parallelism).
    #[arg(long)]
    threads: Option<usize>,
}

#[derive(Subcommand)]
enum Command {
    /// Scan and print the totals, the reconciliation line and unreadable paths.
    Scan(Common),
    /// The largest files by physical size.
    Top {
        #[command(flatten)]
        common: Common,
        #[arg(short, long, default_value_t = 20)]
        count: usize,
    },
    /// The largest directories by physical size.
    Dirs {
        #[command(flatten)]
        common: Common,
        #[arg(short, long, default_value_t = 20)]
        count: usize,
    },
    /// Reconcile the scan against the volume's used space.
    Report(Common),
    /// Scan through a store: reuse directory listings that are still true and rewrite those that changed.
    Rescan {
        #[command(flatten)]
        common: Common,
        /// Directory holding the store (created on first use).
        #[arg(long)]
        store: PathBuf,
        /// List every directory instead of trusting its modification time; sees files that grew in place.
        #[arg(long)]
        exact: bool,
        /// Revalidate only this directory and below, relative to the scan root; the rest comes from the store.
        #[arg(long)]
        only: Option<String>,
    },
    /// Files that differ by physical size between two stores.
    Diff {
        a: PathBuf,
        b: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Print a shell completion script.
    Completions { shell: clap_complete::Shell },
}

#[derive(Serialize)]
struct Listing<'a> {
    schema_version: u32,
    items: &'a [tilefs_core::Item],
    report: &'a Report,
}

fn human(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}

fn run(
    common: &Common,
    f: impl FnOnce(&tilefs_core::Scan, &Report) -> Result<(), serde_json::Error>,
) -> Result<u8, String> {
    let walker = native_walker();
    let mut opts = ScanOptions {
        cross_filesystems: common.cross_filesystems,
        ..ScanOptions::default()
    };
    if let Some(t) = common.threads {
        opts.threads = t;
    }
    let result = scan(walker.as_ref(), &common.path, &opts)
        .map_err(|e| format!("cannot scan {}: {e}", common.path.display()))?;
    let rep = report(&result, volume_usage(&common.path));
    f(&result, &rep).map_err(|e| e.to_string())?;
    Ok(if result.unreadable.is_empty() {
        exit::OK
    } else {
        exit::UNREADABLE
    })
}

fn print_summary(rep: &Report) {
    println!(
        "{}: {} physical, {} logical, {} entries",
        rep.root,
        human(rep.physical),
        human(rep.logical),
        rep.stats.entries + 1
    );
    if let Some(r) = &rep.reconciliation {
        println!(
            "volume used {} = scanned {} + unattributed {}",
            human(r.volume_used),
            human(r.scanned_physical),
            r.unattributed
        );
    }
    for u in &rep.unreadable {
        println!("unreadable: {} (os error {})", u.path, u.errno);
    }
}

fn print_items(items: &[tilefs_core::Item]) {
    for i in items {
        println!("{:>10}  {}", human(i.physical), i.path);
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let outcome = match cli.command {
        Command::Completions { shell } => {
            clap_complete::generate(shell, &mut Cli::command(), "tilefs", &mut std::io::stdout());
            Ok(exit::OK)
        }
        Command::Scan(c) | Command::Report(c) => {
            let json = c.json;
            run(&c, |_, rep| {
                if json {
                    println!("{}", serde_json::to_string_pretty(rep)?);
                } else {
                    print_summary(rep);
                }
                Ok(())
            })
        }
        Command::Rescan {
            common,
            store,
            exact,
            only,
        } => rescan(&common, &store, exact, only.as_deref()),
        Command::Diff { a, b, json } => diff_stores(&a, &b, json),
        Command::Top { common, count } => listing(&common, |s| top_files(&s.tree, count)),
        Command::Dirs { common, count } => listing(&common, |s| top_dirs(&s.tree, count)),
    };
    match outcome {
        Ok(code) => ExitCode::from(code),
        Err(msg) => {
            eprintln!("tilefs: {msg}");
            ExitCode::from(exit::FAILURE)
        }
    }
}

fn listing(
    common: &Common,
    pick: impl FnOnce(&tilefs_core::Scan) -> Vec<tilefs_core::Item>,
) -> Result<u8, String> {
    let json = common.json;
    run(common, |s, rep| {
        let items = pick(s);
        if json {
            println!(
                "{}",
                serde_json::to_string_pretty(&Listing {
                    schema_version: SCHEMA_VERSION,
                    items: &items,
                    report: rep
                })?
            );
        } else {
            print_items(&items);
        }
        Ok(())
    })
}

fn rescan(
    common: &Common,
    store: &std::path::Path,
    exact: bool,
    only: Option<&str>,
) -> Result<u8, String> {
    let walker = native_walker();
    let mut opts = ScanOptions {
        cross_filesystems: common.cross_filesystems,
        ..ScanOptions::default()
    };
    if let Some(t) = common.threads {
        opts.threads = t;
    }
    let st = Store::open(store, &common.path).map_err(|e| e.to_string())?;
    let inc = Incremental {
        store: &st,
        mode: if exact { Mode::Exact } else { Mode::Fast },
        scope: only.map_or(Scope::All, |rel| {
            Scope::Under(rel.trim_matches('/').as_bytes().to_vec())
        }),
    };
    let result = scan_incremental(walker.as_ref(), &common.path, &opts, &inc)
        .map_err(|e| format!("cannot scan {}: {e}", common.path.display()))?;
    let rep = report(&result, volume_usage(&common.path));
    if common.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&rep).map_err(|e| e.to_string())?
        );
    } else {
        print_summary(&rep);
        let s = &rep.stats;
        println!(
            "reuse: {} reused, {} re-read, {} outside scope, {} stat-checked, {} segments written, {} removed, {} corrupt",
            s.directories_reused,
            s.directories_read,
            s.directories_frozen,
            s.directories_stat_checked,
            s.segments_written,
            s.segments_removed,
            s.segments_corrupt
        );
    }
    Ok(if result.unreadable.is_empty() {
        exit::OK
    } else {
        exit::UNREADABLE
    })
}

fn load(store: &std::path::Path) -> Result<tilefs_core::Scan, String> {
    let (st, root) =
        Store::open_existing(store).map_err(|e| format!("{}: {e}", store.display()))?;
    let inc = Incremental {
        store: &st,
        mode: Mode::Fast,
        scope: Scope::Nothing,
    };
    let walker = native_walker();
    scan_incremental(walker.as_ref(), &root, &ScanOptions::default(), &inc)
        .map_err(|e| e.to_string())
}

fn diff_stores(a: &std::path::Path, b: &std::path::Path, json: bool) -> Result<u8, String> {
    let (sa, sb) = (load(a)?, load(b)?);
    let changes = diff(&sa.tree, &sb.tree);
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&changes).map_err(|e| e.to_string())?
        );
    } else {
        for c in &changes {
            println!("{:?} {} {} -> {}", c.kind, c.path, c.before, c.after);
        }
    }
    Ok(exit::OK)
}
