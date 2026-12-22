//! Checks every program whose IDL ships with the app against the build it was
//! reviewed for, in `resources/program-builds.toml`, and against the IDL it
//! was made from. Run daily by `.github/workflows/program-watch.yml`.
//!
//! An entry in that file is a person's statement: this embedded IDL was read
//! against the program running this executable hash. Nothing on chain ties an
//! IDL to a build. The watcher only notices when either side moves:
//!
//! - the program is redeployed (its executable hash changes) or its upgrade
//!   authority changes,
//! - the embedded IDL file changes after the review,
//! - the on-chain IDL our file was made from changes or goes away,
//! - OtterSec starts or stops verifying the running build (mainnet only).
//!
//! What it finds about one program on one network is one finding. Two kinds
//! are reported without needing action: an on-chain IDL that changed in
//! nothing but words and order ([`interface`]), and a program this project
//! deploys (`ours`) that the shipped IDL still fits ([`judge`]).
//!
//! ```text
//! program-watch [--root DIR] [--networks mainnet,devnet] [--markdown FILE]
//!               [--json FILE] [--date YYYY-MM-DD] [--no-osec]
//! ```
//!
//! Node URLs come from `MAINNET_RPC_URL`, `DEVNET_RPC_URL` and
//! `TESTNET_RPC_URL`, or the public endpoints. It exits 1 when something
//! could not be read, and 0 otherwise, findings or not.

mod builds;
mod interface;
mod observe;
mod osec;

use builds::Build;
use interface::same_interface;
use observe::{Code, Observed, PublishedIdl};
use serde::Serialize;
use solana_pubkey::Pubkey;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use wallet_core::{
    idls_from_pack, sha256_bytes, EmbeddedIdl, IdlChainSource, IdlNetwork, IdlOrigin, IdlSource,
    BUILTIN_IDLS,
};

const BUILDS_FILE: &str = "resources/program-builds.toml";

/// An embedded IDL and where it ships from.
struct Shipped {
    idl: EmbeddedIdl,
    /// `core` (compiled in) or `pack` (`resources/idls`).
    home: &'static str,
    sha256: [u8; 32],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
enum Level {
    /// Something moved since the review. Someone should look.
    Change,
    /// Nothing is reviewed yet, or the review no longer covers the file.
    Todo,
    /// Could not be read.
    Error,
    /// A program this project deploys moved, and the shipped IDL still fits.
    Own,
    /// Worth knowing, nothing to do.
    Info,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Finding {
    level: Level,
    program: String,
    program_id: String,
    network: &'static str,
    text: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    program: String,
    program_id: String,
    network: &'static str,
    ships_in: &'static str,
    code: String,
    authority: String,
    verified: String,
    metadata_idl: String,
    anchor_idl: String,
    reviewed: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Report {
    date: String,
    networks: Vec<&'static str>,
    /// Change or todo findings, one for each program and network: what the
    /// scheduled job opens an issue for.
    needs_action: usize,
    errors: usize,
    findings: Vec<Finding>,
    programs: Vec<Row>,
    /// `[[builds]]` entries with what the chain holds now, to be reviewed
    /// and pasted into the builds file.
    suggestions: String,
}

struct Args {
    root: PathBuf,
    networks: Vec<IdlNetwork>,
    markdown: Option<PathBuf>,
    json: Option<PathBuf>,
    date: Option<String>,
    osec: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        root: Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."),
        networks: vec![IdlNetwork::Mainnet, IdlNetwork::Devnet],
        markdown: None,
        json: None,
        date: None,
        osec: true,
    };
    let mut given = std::env::args().skip(1);
    while let Some(flag) = given.next() {
        let mut value = || given.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--root" => args.root = value()?.into(),
            "--networks" => {
                args.networks = value()?
                    .split(',')
                    .map(|key| match IdlNetwork::from_key(key.trim()) {
                        Some(IdlNetwork::Localnet) | None => Err(format!("unknown network {key}")),
                        Some(network) => Ok(network),
                    })
                    .collect::<Result<_, _>>()?
            }
            "--markdown" => args.markdown = Some(value()?.into()),
            "--json" => args.json = Some(value()?.into()),
            "--date" => args.date = Some(value()?),
            "--no-osec" => args.osec = false,
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(args)
}

fn rpc_url(network: IdlNetwork) -> String {
    let (var, default) = match network {
        IdlNetwork::Mainnet => ("MAINNET_RPC_URL", "https://api.mainnet-beta.solana.com"),
        IdlNetwork::Devnet => ("DEVNET_RPC_URL", "https://api.devnet.solana.com"),
        _ => ("TESTNET_RPC_URL", "https://api.testnet.solana.com"),
    };
    std::env::var(var)
        .ok()
        .filter(|url| !url.is_empty())
        .unwrap_or_else(|| default.to_string())
}

fn shipped(root: &Path) -> Result<Vec<Shipped>, String> {
    let mut idls: Vec<Shipped> = BUILTIN_IDLS
        .iter()
        .map(|idl| (EmbeddedIdl::from(idl), "core"))
        .chain({
            let packed = idl_pack::pack_dir(&root.join("resources/idls"))?;
            idls_from_pack(&packed.bytes, &packed.sha256)
                .map_err(|err| err.to_string())?
                .into_iter()
                .map(|idl| (idl, "pack"))
        })
        .map(|(idl, home)| Shipped {
            sha256: sha256_bytes(&idl.json),
            idl,
            home,
        })
        .collect();
    idls.sort_by(|a, b| a.idl.name.cmp(&b.idl.name));
    Ok(idls)
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args = match parse_args() {
        Ok(args) => args,
        Err(err) => {
            eprintln!("program-watch: {err}");
            std::process::exit(2);
        }
    };
    match run(&args).await {
        Ok(report) => {
            print!("{}", markdown(&report));
            if report.errors > 0 {
                std::process::exit(1);
            }
        }
        Err(err) => {
            eprintln!("program-watch: {err}");
            std::process::exit(1);
        }
    }
}

async fn run(args: &Args) -> Result<Report, String> {
    let shipped = shipped(&args.root)?;
    let ties = builds::read(&args.root.join(BUILDS_FILE))?;
    let osec = if args.osec {
        Some(osec::Client::new()?)
    } else {
        None
    };
    let date = args.date.clone().unwrap_or_else(today);

    let mut observed = Vec::new();
    for &network in &args.networks {
        let ids: Vec<Pubkey> = shipped_on(&shipped, network)
            .map(|item| item.idl.program_id)
            .collect();
        let rpc = wallet_rpc::Rpc::connect(&rpc_url(network));
        observed.push((
            network,
            observe::observe(&rpc, osec.as_ref(), network, &ids).await,
        ));
    }
    let report = report(&shipped, &ties, &observed, date);
    if let Some(path) = &args.markdown {
        std::fs::write(path, markdown(&report))
            .map_err(|err| format!("{}: {err}", path.display()))?;
    }
    if let Some(path) = &args.json {
        let json = serde_json::to_string_pretty(&report).map_err(|err| err.to_string())?;
        std::fs::write(path, json).map_err(|err| format!("{}: {err}", path.display()))?;
    }
    Ok(report)
}

fn shipped_on(shipped: &[Shipped], network: IdlNetwork) -> impl Iterator<Item = &Shipped> {
    shipped.iter().filter(move |item| item.idl.runs_on(network))
}

/// `observed` holds, for each network, what [`shipped_on`] gives in its order.
fn report(
    shipped: &[Shipped],
    ties: &[Build],
    observed: &[(IdlNetwork, Result<Vec<Observed>, String>)],
    date: String,
) -> Report {
    let mut findings = Vec::new();
    let mut programs = Vec::new();
    let mut suggestions = String::new();
    for (network, observed) in observed {
        let network = *network;
        let observed = match observed {
            Ok(observed) => observed,
            Err(err) => {
                findings.push(Finding {
                    level: Level::Error,
                    program: "every program".into(),
                    program_id: String::new(),
                    network: network.key(),
                    text: err.clone(),
                });
                continue;
            }
        };
        for (item, seen) in shipped_on(shipped, network).zip(observed) {
            let tie = ties
                .iter()
                .find(|tie| tie.program_id == item.idl.program_id && tie.network == network);
            let judged = judge(item, network, seen, tie);
            let stale = judged
                .iter()
                .any(|finding| matches!(finding.level, Level::Change | Level::Todo | Level::Own));
            if stale {
                suggestions.push_str(&suggestion(item, network, seen, tie, &date));
            }
            findings.extend(judged);
            programs.push(row(item, network, seen, tie));
        }
    }
    // Every entry should name an IDL that still ships on that network.
    for tie in ties {
        let known =
            shipped_on(shipped, tie.network).any(|item| item.idl.program_id == tie.program_id);
        if !known && observed.iter().any(|(network, _)| *network == tie.network) {
            findings.push(Finding {
                level: Level::Todo,
                program: tie.program_id.to_string(),
                program_id: tie.program_id.to_string(),
                network: tie.network.key(),
                text: format!(
                    "{BUILDS_FILE} has an entry for a program no embedded IDL reads on this network. Remove it."
                ),
            });
        }
    }
    findings.sort_by_key(|finding| finding.level);
    Report {
        date,
        networks: observed.iter().map(|(network, _)| network.key()).collect(),
        needs_action: findings
            .iter()
            .filter(|finding| matches!(finding.level, Level::Change | Level::Todo))
            .count(),
        errors: findings
            .iter()
            .filter(|finding| finding.level == Level::Error)
            .count(),
        findings,
        programs,
        suggestions,
    }
}

/// The findings about one program on one network: one for all that moved, then
/// one for each thing that could not be read and each note.
///
/// A program of ours ([`Build::ours`]) that moved is [`Level::Own`] unless the
/// shipped IDL may not describe what runs now: a new build that does not
/// publish an IDL of the same interface, or an IDL file nobody reviewed. An
/// authority nobody recorded counts too: the next build may not be ours.
fn judge(
    item: &Shipped,
    network: IdlNetwork,
    seen: &Observed,
    tie: Option<&Build>,
) -> Vec<Finding> {
    let ours = tie.is_some_and(|tie| tie.ours);
    // What moved. `Level::Info` when nobody has to look at it.
    let mut moved: Vec<(Level, String)> = Vec::new();
    let mut other: Vec<(Level, String)> = Vec::new();
    // Whether one of ours counts after all.
    let mut in_doubt = false;

    match (&seen.code, tie) {
        (Err(err), _) => other.push((Level::Error, format!("Could not read the program: {err}"))),
        (Ok(_), None) => moved.push((
            Level::Todo,
            format!("No reviewed build. Check the IDL against the running program, then add the suggested entry to {BUILDS_FILE}."),
        )),
        (Ok(code), Some(tie)) => {
            match (code, tie.program_hash) {
                (Code::Native, None) => {}
                (Code::Program(now), Some(was)) if now.hash != was => {
                    moved.push((
                        Level::Change,
                        format!(
                            "Redeployed: the executable hash was {}, now {}.{} Review the new build against the IDL, then update the entry.",
                            hex::encode(was),
                            hex::encode(now.hash),
                            match seen.verified() {
                                Some(build) => format!(" OtterSec verifies it as {} at {}.", build.repo, build.commit),
                                None => String::new(),
                            },
                        ),
                    ));
                    if ours && !publishes_what_ships(item, network, seen) {
                        in_doubt = true;
                        // Otherwise what became of that IDL is said below.
                        if source_idl(item, network, seen).is_none() {
                            moved.push((
                                Level::Change,
                                "Our file was not made from an IDL it publishes, so nothing says it still fits.".into(),
                            ));
                        }
                    }
                }
                (Code::Program(_), Some(_)) => {}
                _ => {
                    in_doubt = true;
                    moved.push((Level::Change, "The program moved between a native and a deployed program.".into()));
                }
            }
            if let Code::Program(now) = code {
                if now.authority != tie.authority {
                    in_doubt = true;
                    moved.push((
                        Level::Change,
                        format!(
                            "The upgrade authority was {}, now {}.",
                            authority(tie.authority.as_ref()),
                            authority(now.authority.as_ref())
                        ),
                    ));
                }
            }
            if tie.idl_sha256 != item.sha256 {
                in_doubt = true;
                moved.push((
                    Level::Todo,
                    format!(
                        "The embedded IDL changed after the review (reviewed {}, ships {}). Check it against the build and update idlSha256.",
                        short(&tie.idl_sha256),
                        short(&item.sha256)
                    ),
                ));
            }
            match (&seen.builds, tie.verified, seen.verified()) {
                (Some(Ok(_)), Some(_), None) => moved.push((
                    Level::Change,
                    "OtterSec no longer verifies the running build. The entry says it did.".into(),
                )),
                (Some(Ok(_)), None, Some(build)) => other.push((
                    Level::Info,
                    format!(
                        "OtterSec verifies the running build from {} at {}{}. The entry could say so.",
                        build.repo,
                        build.commit,
                        match build.signer {
                            Some(signer) => format!(", uploaded by {signer}"),
                            None => String::new(),
                        }
                    ),
                )),
                _ => {}
            }
        }
    }

    if let Some(Err(err)) = &seen.builds {
        other.push((Level::Info, format!("OtterSec could not be asked: {err}")));
    }

    // The on-chain IDL a file was made from, on the network it was read on.
    if let Some((source, name, now)) = source_idl(item, network, seen) {
        match now {
            Ok(Some(now)) if now.sha256 == source.sha256 => {}
            Ok(Some(now)) => {
                let same = same_interface(&item.idl.json, &now.json);
                moved.push((
                    if same { Level::Info } else { Level::Change },
                    format!(
                        "The {name} IDL our file was made from changed on chain: {} then, {} now. {}",
                        short(&source.sha256),
                        hex::encode(now.sha256),
                        if same {
                            "It has the same instructions, accounts and types as our file: only docs, display text, order or version differ."
                        } else {
                            "Compare them and update the file and its source sha256."
                        }
                    ),
                ));
            }
            Ok(None) => moved.push((
                Level::Change,
                format!("The {name} IDL our file was made from is no longer on chain."),
            )),
            Err(err) => other.push((
                Level::Error,
                format!("The {name} IDL could not be read: {err}"),
            )),
        }
    } else {
        for (name, now) in [
            ("program-metadata", &seen.metadata_idl),
            ("Anchor", &seen.anchor_idl),
        ] {
            if let Ok(Some(now)) = now {
                other.push((
                    Level::Info,
                    format!(
                        "Publishes an IDL in its {name} account ({}). Our file is made from {}.",
                        short(&now.sha256),
                        source_text(&item.idl.source)
                    ),
                ));
            }
        }
    }

    let finding = |(level, text)| Finding {
        level,
        program: item.idl.name.clone(),
        program_id: item.idl.program_id.to_string(),
        network: network.key(),
        text,
    };
    let level = if ours && !in_doubt {
        Level::Own
    } else {
        let levels = moved.iter().map(|(level, _)| *level);
        levels.min().unwrap_or(Level::Info)
    };
    let texts: Vec<String> = moved.into_iter().map(|(_, text)| text).collect();
    (!texts.is_empty())
        .then(|| (level, texts.join(" ")))
        .into_iter()
        .chain(other)
        .map(finding)
        .collect()
}

/// The on-chain IDL our file was made from, when that is on `network`: what it
/// was, the account's name, and what the account holds now.
fn source_idl<'a>(
    item: &Shipped,
    network: IdlNetwork,
    seen: &'a Observed,
) -> Option<(IdlChainSource, &'static str, &'a PublishedIdl)> {
    let source = item.idl.source.chain()?;
    (source.network == network).then_some(match source.account {
        IdlOrigin::ProgramMetadata => (source, "program-metadata", &seen.metadata_idl),
        _ => (source, "Anchor", &seen.anchor_idl),
    })
}

/// Whether the program publishes the IDL our file was made from, or one that
/// reads the same as our file.
fn publishes_what_ships(item: &Shipped, network: IdlNetwork, seen: &Observed) -> bool {
    let Some((source, _, Ok(Some(now)))) = source_idl(item, network, seen) else {
        return false;
    };
    now.sha256 == source.sha256 || same_interface(&item.idl.json, &now.json)
}

fn row(item: &Shipped, network: IdlNetwork, seen: &Observed, tie: Option<&Build>) -> Row {
    let idl = |found: &PublishedIdl| match found {
        Ok(Some(idl)) => short(&idl.sha256),
        Ok(None) => "none".into(),
        Err(_) => "unreadable".into(),
    };
    Row {
        program: item.idl.name.clone(),
        program_id: item.idl.program_id.to_string(),
        network: network.key(),
        ships_in: item.home,
        code: match &seen.code {
            Ok(Code::Native) => "native".into(),
            Ok(Code::Program(code)) => short(&code.hash),
            Err(_) => "unreadable".into(),
        },
        authority: match &seen.code {
            Ok(Code::Program(code)) => authority(code.authority.as_ref()),
            _ => "-".into(),
        },
        verified: match (&seen.builds, seen.verified()) {
            (None, _) => "-".into(),
            (Some(Err(_)), _) => "unreachable".into(),
            (Some(Ok(_)), Some(build)) => format!("{}@{}", build.repo, short_commit(&build.commit)),
            (Some(Ok(_)), None) => "no".into(),
        },
        metadata_idl: idl(&seen.metadata_idl),
        anchor_idl: idl(&seen.anchor_idl),
        reviewed: tie.map_or_else(|| "never".into(), |tie| tie.reviewed.clone()),
    }
}

fn suggestion(
    item: &Shipped,
    network: IdlNetwork,
    seen: &Observed,
    tie: Option<&Build>,
    date: &str,
) -> String {
    let Ok(code) = &seen.code else {
        return String::new();
    };
    let mut out = String::new();
    let _ = writeln!(out, "[[builds]]");
    let _ = writeln!(
        out,
        "# {} ({}). Check that the IDL describes this build before committing.",
        item.idl.name, item.home
    );
    let _ = writeln!(out, "programId = \"{}\"", item.idl.program_id);
    let _ = writeln!(out, "network = \"{}\"", network.key());
    match code {
        Code::Native => {
            let _ = writeln!(out, "programHash = \"{}\"", builds::NATIVE);
        }
        Code::Program(code) => {
            let _ = writeln!(out, "programHash = \"{}\"", hex::encode(code.hash));
            if let Some(key) = code.authority {
                let _ = writeln!(out, "authority = \"{key}\"");
            }
        }
    }
    let _ = writeln!(out, "idlSha256 = \"{}\"", hex::encode(item.sha256));
    let verified = seen.verified();
    let unchanged = match (code, tie.and_then(|tie| tie.program_hash)) {
        (Code::Program(code), Some(was)) => code.hash == was,
        _ => false,
    };
    match (verified, tie.and_then(|tie| tie.source.as_ref())) {
        (Some(build), _) => {
            let _ = writeln!(
                out,
                "source = {{ repo = \"{}\", commit = \"{}\" }}",
                build.repo, build.commit
            );
            if let Some(signer) = build.signer {
                let _ = writeln!(out, "verified = \"{signer}\"");
            }
        }
        (None, Some((repo, commit))) if unchanged => {
            let _ = writeln!(
                out,
                "source = {{ repo = \"{repo}\", commit = \"{commit}\" }}"
            );
        }
        _ => {
            let _ = writeln!(
                out,
                "# source = {{ repo = \"\", commit = \"\" }}  # the commit you read, if known"
            );
        }
    }
    if tie.is_some_and(|tie| tie.ours) {
        let _ = writeln!(out, "ours = true");
    }
    let _ = writeln!(out, "reviewed = \"{date}\"");
    out.push('\n');
    out
}

fn markdown(report: &Report) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "# Program watch\n");
    let _ = writeln!(
        out,
        "Checked {} on {}. {} need action, {} could not be read.\n",
        report.date,
        report.networks.join(", "),
        report.needs_action,
        report.errors
    );
    for (level, title) in [
        (Level::Change, "Changed since the review"),
        (Level::Todo, "To review"),
        (Level::Error, "Could not read"),
        (Level::Own, "Programs we deploy"),
        (Level::Info, "Notes"),
    ] {
        let found: Vec<&Finding> = report
            .findings
            .iter()
            .filter(|finding| finding.level == level)
            .collect();
        if found.is_empty() {
            continue;
        }
        let _ = writeln!(out, "## {title}\n");
        if level == Level::Own {
            let _ = writeln!(
                out,
                "The shipped IDL still fits these, so they need no action before a release.\n"
            );
        }
        for finding in found {
            let _ = writeln!(
                out,
                "- **{}** on {} (`{}`): {}",
                finding.program, finding.network, finding.program_id, finding.text
            );
        }
        out.push('\n');
    }
    let _ = writeln!(out, "## Programs\n");
    let _ = writeln!(
        out,
        "| Program | Network | Ships in | Executable | Authority | Verified build | program-metadata IDL | Anchor IDL | Reviewed |"
    );
    let _ = writeln!(
        out,
        "| --- | --- | --- | --- | --- | --- | --- | --- | --- |"
    );
    for row in &report.programs {
        let _ = writeln!(
            out,
            "| {} | {} | {} | `{}` | {} | {} | `{}` | `{}` | {} |",
            row.program,
            row.network,
            row.ships_in,
            row.code,
            row.authority,
            row.verified,
            row.metadata_idl,
            row.anchor_idl,
            row.reviewed
        );
    }
    if !report.suggestions.is_empty() {
        let _ = writeln!(
            out,
            "\n## Suggested entries for `{BUILDS_FILE}`\n\nWhat the chain holds now. Put an entry in place of the program's old one only after checking its IDL against that build. An IDL file updated for it has a new `idlSha256`.\n"
        );
        let _ = writeln!(out, "```toml\n{}```", report.suggestions);
    }
    out
}

fn source_text(source: &IdlSource) -> String {
    match source {
        IdlSource::Chain(source) => format!(
            "the {} IDL on {}",
            match source.account {
                IdlOrigin::ProgramMetadata => "program-metadata",
                _ => "Anchor",
            },
            source.network.key()
        ),
        IdlSource::Repository { url } => url.to_string(),
        IdlSource::Hand => "transactions, by hand".into(),
    }
}

fn authority(key: Option<&Pubkey>) -> String {
    key.map_or_else(|| "none (frozen)".into(), Pubkey::to_string)
}

fn short(hash: &[u8; 32]) -> String {
    hex::encode(&hash[..6])
}

fn short_commit(commit: &str) -> &str {
    commit.get(..10).unwrap_or(commit)
}

/// Today in UTC, as `YYYY-MM-DD`.
fn today() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    // Howard Hinnant's days-to-civil.
    let z = (secs / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// The run of 2026-12-21, after which the issue listed Vector's Ed25519
/// verifier (ours) and Hylo Earn Pool (not ours) among others.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::observe::Published;
    use wallet_core::program_code::ProgramCode;

    const BUILDS: &str = r#"
[[builds]]
programId = "24NFe1yqfouGJXoA9U5AwwCtDbfh5gpm71JfBVzsnibN"
network = "devnet"
programHash = "7c5e7e11493eef1f2de3b8141d0732e1cbc68c9470d0023633feced8cc9b86ae"
authority = "HfS8bGrFqfMCkh4wjUdTzqVQggx1eRc4V16SJycmVYJH"
idlSha256 = "80818fbca2754cddc7f740e89aab5e5bf11fc3f116909b6e55749fe0ee77dc48"
ours = true
reviewed = "2026-12-18"

[[builds]]
programId = "HysTabVUfmQBFcmzu1ctRd1Y1fxd66RBpboy1bmtDSQQ"
network = "mainnet"
programHash = "94aade9f612b54bd33d4be5fd1a294cef52e9f8c20496f63bbf2d67b65bed03f"
authority = "GzyhwK4y7EKPEevAMc2TEpgi1Y3znwj14FUzkHmCMiNP"
idlSha256 = "80818fbca2754cddc7f740e89aab5e5bf11fc3f116909b6e55749fe0ee77dc48"
reviewed = "2026-11-12"
"#;
    const VERIFIER_NOW: &str = "6fdb6e8bbf3bbff65ea0942135a6a7b729aba9f72c4eb607e555b5edcfa3e1e9";
    const HYLO_NOW: &str = "cd65fbb886a5d5f30779de53fffa7bf49c32f5853cacdc206d1755ef5b4dde2d";

    /// The verifier's IDL as shipped that day, and as published after the
    /// redeploy: only its version moved.
    fn idl_then() -> String {
        include_str!("recorded/vector-ed25519.json").replace("\r\n", "\n")
    }

    fn idl_now() -> String {
        idl_then().replace("\"0.1.0\"", "\"0.1.0-rc.2\"")
    }

    fn sha(hex: &str) -> [u8; 32] {
        hex::decode(hex).unwrap().try_into().unwrap()
    }

    fn published(json: &str) -> PublishedIdl {
        Ok(Some(Published {
            sha256: sha256_bytes(json.as_bytes()),
            json: json.as_bytes().to_vec(),
        }))
    }

    /// One program: what ships, what was reviewed, and what the chain holds.
    struct Case {
        item: Shipped,
        tie: Build,
        seen: Observed,
    }

    impl Case {
        fn code(&mut self) -> &mut ProgramCode {
            match &mut self.seen.code {
                Ok(Code::Program(code)) => code,
                other => panic!("{other:?}"),
            }
        }

        fn report(self) -> Report {
            report(
                &[self.item],
                std::slice::from_ref(&self.tie),
                &[(self.tie.network, Ok(vec![self.seen]))],
                "2026-12-21".into(),
            )
        }

        fn only_finding(self) -> (Level, String, usize) {
            let mut report = self.report();
            assert_eq!(report.findings.len(), 1, "{:?}", report.findings);
            let finding = report.findings.remove(0);
            (finding.level, finding.text, report.needs_action)
        }
    }

    /// A program as reviewed, nothing moved, publishing the IDL that ships.
    fn as_reviewed(entry: usize) -> Case {
        let tie = builds::parse(BUILDS).unwrap().remove(entry);
        let idl = idl_then();
        Case {
            item: Shipped {
                idl: EmbeddedIdl {
                    program_id: tie.program_id,
                    name: "program".into(),
                    json: idl.as_bytes().into(),
                    networks: vec![tie.network],
                    source: IdlSource::Chain(IdlChainSource {
                        network: tie.network,
                        account: IdlOrigin::ProgramMetadata,
                        sha256: sha256_bytes(idl.as_bytes()),
                    }),
                    changes: String::new(),
                },
                home: "core",
                sha256: sha256_bytes(idl.as_bytes()),
            },
            seen: Observed {
                code: Ok(Code::Program(ProgramCode {
                    hash: tie.program_hash.unwrap(),
                    authority: tie.authority,
                })),
                metadata_idl: published(&idl),
                anchor_idl: Ok(None),
                builds: None,
            },
            tie,
        }
    }

    fn verifier_redeployed() -> Case {
        let mut case = as_reviewed(0);
        case.code().hash = sha(VERIFIER_NOW);
        case.seen.metadata_idl = published(&idl_now());
        case
    }

    fn hylo_redeployed() -> Case {
        let mut case = as_reviewed(1);
        case.code().hash = sha(HYLO_NOW);
        case
    }

    #[test]
    fn the_recorded_idls_are_the_ones_the_run_saw() {
        assert_eq!(short(&sha256_bytes(idl_then().as_bytes())), "80818fbca275");
        assert_eq!(short(&sha256_bytes(idl_now().as_bytes())), "386c43315691");
    }

    #[test]
    fn nothing_moved_is_a_clean_report() {
        for entry in 0..2 {
            let report = as_reviewed(entry).report();
            assert!(report.findings.is_empty(), "{:?}", report.findings);
            assert!(report.suggestions.is_empty());
        }
    }

    #[test]
    fn our_redeploy_the_shipped_idl_still_fits_needs_no_action() {
        let report = verifier_redeployed().report();
        assert_eq!((report.needs_action, report.errors), (0, 0));
        assert_eq!(report.findings.len(), 1);
        assert_eq!(report.findings[0].level, Level::Own);
        let text = markdown(&report);
        assert!(text.contains("## Programs we deploy"), "{text}");
        assert!(text.contains(VERIFIER_NOW), "{text}");
        assert!(
            text.contains("same instructions, accounts and types"),
            "{text}"
        );
    }

    #[test]
    fn our_redeploy_counts_when_the_shipped_idl_may_not_fit() {
        let mut other_interface = verifier_redeployed();
        let changed = idl_now().replacen("\"isSigner\": false", "\"isSigner\": true", 1);
        assert_ne!(changed, idl_now());
        other_interface.seen.metadata_idl = published(&changed);

        let mut publishes_none = verifier_redeployed();
        publishes_none.seen.metadata_idl = Ok(None);

        let mut nothing_to_compare = verifier_redeployed();
        nothing_to_compare.item.idl.source = IdlSource::Hand;
        nothing_to_compare.seen.metadata_idl = Ok(None);

        let mut new_authority = verifier_redeployed();
        new_authority.code().authority = Some(Pubkey::new_from_array([7; 32]));

        let mut file_not_reviewed = verifier_redeployed();
        file_not_reviewed.tie.idl_sha256 = [7; 32];

        for case in [
            other_interface,
            publishes_none,
            nothing_to_compare,
            new_authority,
            file_not_reviewed,
        ] {
            let (level, text, needs_action) = case.only_finding();
            assert_eq!((level, needs_action), (Level::Change, 1), "{text}");
        }
    }

    /// The build is still the one the file was read against.
    #[test]
    fn a_new_idl_for_our_reviewed_build_does_not_count() {
        let mut case = as_reviewed(0);
        case.seen.metadata_idl =
            published(&idl_then().replacen("\"isSigner\": false", "\"isSigner\": true", 1));
        let (level, _, needs_action) = case.only_finding();
        assert_eq!((level, needs_action), (Level::Own, 0));
    }

    #[test]
    fn a_redeploy_of_another_project_counts_whatever_its_idl() {
        let (level, _, needs_action) = hylo_redeployed().only_finding();
        assert_eq!((level, needs_action), (Level::Change, 1));

        let mut both = hylo_redeployed();
        both.seen.metadata_idl = published(&idl_now());
        let (level, text, needs_action) = both.only_finding();
        assert_eq!((level, needs_action), (Level::Change, 1));
        assert!(
            text.contains("Redeployed") && text.contains("changed on chain"),
            "{text}"
        );
        assert!(
            text.contains("same instructions, accounts and types"),
            "{text}"
        );
    }

    #[test]
    fn another_projects_idl_counts_only_when_its_interface_changed() {
        let mut words = as_reviewed(1);
        words.seen.metadata_idl = published(&idl_now());
        let report = words.report();
        assert_eq!(report.needs_action, 0);
        assert_eq!(report.findings[0].level, Level::Info);

        let mut interface = as_reviewed(1);
        interface.seen.metadata_idl =
            published(&idl_then().replacen("\"isSigner\": false", "\"isSigner\": true", 1));
        let (level, text, needs_action) = interface.only_finding();
        assert_eq!((level, needs_action), (Level::Change, 1));
        assert!(text.contains("Compare them"), "{text}");

        let mut gone = as_reviewed(1);
        gone.seen.metadata_idl = Ok(None);
        assert_eq!(gone.report().needs_action, 1);
    }

    #[test]
    fn what_could_not_be_read_is_an_error_ours_or_not() {
        for entry in 0..2 {
            let mut code = as_reviewed(entry);
            code.seen.code = Err("no account at this address".into());
            assert_eq!(code.report().errors, 1);

            let mut idl = as_reviewed(entry);
            idl.seen.metadata_idl = Err("cut short".into());
            assert_eq!(idl.report().errors, 1);
        }
        let Case { item, tie, .. } = as_reviewed(0);
        let down = [(tie.network, Err("node down".to_string()))];
        assert_eq!(report(&[item], &[tie], &down, String::new()).errors, 1);
    }

    #[test]
    fn a_suggested_entry_put_in_place_of_the_old_one_settles_the_program() {
        for case in [verifier_redeployed as fn() -> Case, hylo_redeployed] {
            let mut entries = builds::parse(&case().report().suggestions).unwrap();
            assert_eq!(entries.len(), 1);
            let mut settled = case();
            assert_eq!(entries[0].ours, settled.tie.ours);
            settled.tie = entries.remove(0);
            // The source's sha256 is in the IDL's own record, not in the entry.
            settled.seen.metadata_idl = published(&idl_then());
            assert!(settled.report().findings.is_empty());
        }
    }

    #[test]
    fn a_program_without_an_entry_counts() {
        let Case { item, tie, seen } = verifier_redeployed();
        let report = report(
            &[item],
            &[],
            &[(tie.network, Ok(vec![seen]))],
            String::new(),
        );
        assert_eq!(report.needs_action, 1);
    }

    /// Vector, its verifiers and the clear signing program. The programmatic
    /// signer is upstream's deployment.
    #[test]
    fn the_checked_in_file_marks_the_programs_we_deploy() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let ours: Vec<Build> = builds::read(&root.join(BUILDS_FILE))
            .unwrap()
            .into_iter()
            .filter(|tie| tie.ours)
            .collect();
        for idl in &BUILTIN_IDLS {
            let named = idl.name.starts_with("vector") || idl.name == "squadsClearSigning";
            let marked = ours.iter().any(|tie| tie.program_id == idl.program_id);
            assert_eq!(marked, named, "{}", idl.name);
        }
        assert_eq!(ours.len(), 7);
    }
}
