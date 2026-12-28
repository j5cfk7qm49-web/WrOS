//! Non-interactive appliance diagnostics. No mutation unless explicitly creating
//! a brand-new tutorial directory. Status is read-only, not a system setup.
use anyhow::{Result, bail};
use std::path::PathBuf;
use wros_sys::{Backend, Reply, Request};

pub fn command(mut args: impl Iterator<Item = String>) -> Result<()> {
    match args.next().as_deref() {
        Some("status") => {
            let simulated = match args.next().as_deref() {
                None => false,
                Some("--simulate") => true,
                Some(other) => bail!("unknown status option {other}"),
            };
            if args.next().is_some() {
                bail!("too many status arguments");
            }
            let mut backend: Box<dyn Backend> = if simulated {
                Box::new(wros_sys::Simulated::laptop())
            } else {
                Box::new(wros_sys::linux::Linux::default())
            };
            let Reply::Snapshot(snapshot) = backend.request(Request::Refresh)? else {
                bail!("invalid status response");
            };
            println!("{}", serde_json::to_string_pretty(&snapshot)?);
        }
        Some("tutorial-demo") => {
            let root = args.next().map(PathBuf::from).ok_or_else(|| {
                anyhow::anyhow!("supply a NEW tutorial folder; existing directories are refused")
            })?;
            if args.next().is_some() {
                bail!("too many tutorial arguments");
            }
            grimoire_core::tutorial::create_demo(&root)?;
            println!(
                "Safe demo created at {}\nOpen it with: grimoire {}\n\
                 Press Esc for Help › Interactive tutorial.",
                root.display(),
                root.display()
            );
        }
        Some("prose") => prose_command(args)?,
        Some("backup") => backup_command(args)?,
        Some("outline" | "brain") => outline_command(args)?,
        Some("lexicon") => {
            let query = args
                .next()
                .ok_or_else(|| anyhow::anyhow!("supply a quoted word/phrase"))?;
            let root = match args.next().as_deref() {
                None => grimoire_core::env_setting("WORDNET_DIR")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from(wros_sys::paths::WORDNET_DIR)),
                Some("--data") => args
                    .next()
                    .map(PathBuf::from)
                    .ok_or_else(|| anyhow::anyhow!("supply the local WordNet 3.0 folder"))?,
                Some(other) => bail!("unknown dictionary option {other}"),
            };
            if args.next().is_some() {
                bail!("too many dictionary arguments");
            }
            let lookup = grimoire_core::lexicon::Dictionary::open(&root)?.lookup(&query)?;
            println!("{}", serde_json::to_string_pretty(&lookup)?);
        }
        Some("check-config") => {
            let root = args
                .next()
                .map(PathBuf::from)
                .ok_or_else(|| anyhow::anyhow!("supply the manuscript folder"))?;
            if !root.join("manuscript").is_dir() {
                bail!("not a project (no manuscript directory)");
            }
            if args.next().is_some() {
                bail!("too many configuration arguments");
            }
            let layout = grimoire_core::workspaces::Store::load(&root)?;
            let tutorial = grimoire_core::tutorial::Store::load(&root)?;
            let pins = grimoire_core::pins::Store::load(&root)?;
            let journal = grimoire_core::journal::validate_existing(&root)?;
            let workflow = grimoire_core::workflow::Store::load(&root)?;
            // The same loader the app saves with, so the audit accepts every
            // settings file the app can write.
            let _productivity = grimoire_core::productivity::Settings::load(&root)?;
            // Read-only: the audit never folds, recovers or archives ledger parts.
            let ledger = grimoire_core::accounting::Ledger::inspect(&root);
            if !ledger.complete {
                bail!(
                    "operation ledger unavailable/incomplete: {}; originals retained",
                    ledger.warning
                );
            }
            let challenge_days = grimoire_core::challenges::validate_existing(&root)?;
            let (spark_days, spark_assignments) = grimoire_core::spark::validate_existing(&root)?;
            let _checks = grimoire_core::diagnostics::preferences::NovelPreferences::load(&root)?;
            let _personal_checks = std::env::var_os("HOME")
                .map(PathBuf::from)
                .map(|home| {
                    grimoire_core::diagnostics::preferences::PersonalPreferences::load(&home)
                })
                .transpose()?;
            let groups = ledger.known.len();
            let scratch_count = workflow.state.notes.len();
            println!(
                "Layout schema {} validated; {} workspaces. Tutorial schema {} validated. Pins schema {} validated; {} references (source availability checked in UI). {journal} journal date files validated (other filenames not interpreted). Workflow schema 1 validated; {scratch_count} scratchpad references (sources checked in UI). Productivity schema 1 validated; {groups} recorded operation groups; {challenge_days} challenge date files validated (other filenames not interpreted). Spark schema 1 validated; {spark_days} fixed daily / {spark_assignments} optional assignment files. Diagnostic schema 1 validated (including personal profile when HOME is set); no analyzer started. No files changed.",
                layout.state.version,
                layout.state.workspaces.len(),
                tutorial.progress.version,
                pins.state.version,
                pins.state.pins.len()
            );
        }
        Some("docs-audit") => {
            let original = args.next().map(PathBuf::from).ok_or_else(|| {
                anyhow::anyhow!(
                    "supply the original scene Markdown file and the returned Google Docs file"
                )
            })?;
            let returned = args.next().map(PathBuf::from).ok_or_else(|| {
                anyhow::anyhow!("supply the returned Google Docs Markdown/text file")
            })?;
            if args.next().is_some() {
                bail!("too many docs-audit arguments");
            }
            let orig_text = read_audit_text(&original)?;
            let ret_text = read_audit_text(&returned)?;
            let audit = grimoire_core::cloud::evaluate_google_docs_roundtrip(&orig_text, &ret_text);
            println!("{}", serde_json::to_string_pretty(&audit)?);
            if !audit.lossless {
                bail!(
                    "Google Docs round-trip is not lossless; do not overwrite the canonical scene"
                );
            }
        }
        Some("version") => println!(
            "WrOS (Writer's OS) 0.1.0-dev · Grimoire {} · upstream base f3ca1e8",
            env!("CARGO_PKG_VERSION")
        ),
        None | Some("help" | "--help" | "-h") => println!(concat!(
            "WrOS (Writer's OS)\n\n",
            "  grimoire wros status [--simulate]         ",
            "read-only JSON status (alias: writingdeck)\n",
            "  grimoire wros tutorial-demo DIR          create a NEW safe demo\n",
            "  grimoire wros outline COMMAND            list, show, recover, checkpoint, export-bundle, inspect-bundle or restore-bundle\n",
            "  grimoire wros lexicon WORD [--data DIR]  ",
            "local WordNet 3.0 senses/antonyms (read-only)\n",
            "  grimoire wros check-config DIR           validate without rewriting\n",
            "  grimoire wros docs-audit ORIG_MD RET_MD  ",
            "audit Google Docs round-trip fidelity\n",
            "  grimoire wros version                    application/base identification\n\n",
            "Main UI: Esc or F10 menu bar, Ctrl-D focus.\n",
            "On a WrOS computer these pages are in /run/current-system/sw/share/doc/wros:\n",
            "OS build and installation: docs/INSTALLATION.md\n",
            "Current limitations: docs/FEATURE_MATRIX.md"
        )),
        Some(other) => {
            bail!("unknown WrOS command {other}; try grimoire wros help (alias: writingdeck)")
        }
    }
    Ok(())
}

fn outline_command(mut args: impl Iterator<Item = String>) -> Result<()> {
    use crate::app::outline::{default_commonplace_path, migrate_commonplace};
    use grimoire_brain::bounded_store::PagedBrain;
    use grimoire_brain::model::{NodeId, Place};

    let live = default_commonplace_path();
    let action = args.next().unwrap_or_default();
    match action.as_str() {
        "export-bundle" => return crate::wros_cli_bundle::export_bundle_command(args, &live),
        "inspect-bundle" => return crate::wros_cli_bundle::inspect_bundle_command(args),
        "restore-bundle" => return crate::wros_cli_bundle::restore_bundle_command(args, &live),
        _ => {}
    }
    let requested = args.next().map(PathBuf::from);
    let use_live = action == "checkpoint" && requested.is_none();
    let help = "Use outline list FOLDER, outline show FOLDER NOTE-ID, \
                outline recover FOLDER NOTE-ID, outline checkpoint [FOLDER], \
                outline export-bundle DEST, outline inspect-bundle BUNDLE, or \
                outline restore-bundle BUNDLE NEW_DIR [--require-blobs]";
    let root = match (action.as_str(), requested) {
        ("list" | "show" | "recover", Some(path)) => path,
        ("checkpoint", path) => path.unwrap_or_else(|| live.clone()),
        _ => bail!("{help}"),
    };
    let node = match action.as_str() {
        "show" | "recover" => Some(
            args.next()
                .ok_or_else(|| anyhow::anyhow!("Supply an Outline note ID"))?
                .parse::<NodeId>()
                .map_err(anyhow::Error::msg)?,
        ),
        _ => None,
    };
    if args.next().is_some() {
        bail!("{help}");
    }
    if use_live {
        migrate_commonplace(&live)?;
    }
    if !root.join("store/journal").is_dir() {
        bail!("Choose a folder with an existing Commonplace store");
    }
    let root = root.canonicalize()?;
    if action == "recover"
        && [&live, &live.with_file_name("Brain")]
            .iter()
            .any(|path| path.canonicalize().is_ok_and(|path| path == root))
    {
        bail!("Choose an isolated Commonplace restore as the source");
    }
    let temporary = tempfile::tempdir()?;
    let mut source =
        PagedBrain::open_library(&root, temporary.path()).map_err(anyhow::Error::msg)?;
    match (action.as_str(), node) {
        ("checkpoint", _) => {
            source.checkpoint().map_err(anyhow::Error::msg)?;
            println!("Commonplace checkpoint verified.");
        }
        ("show" | "recover", Some(node)) => {
            let text = source
                .note(node)
                .map_err(anyhow::Error::msg)?
                .ok_or_else(|| {
                    anyhow::anyhow!("This note is hidden or missing in the isolated store")
                })?;
            if action == "show" {
                println!("{text}");
            } else {
                migrate_commonplace(&live)?;
                let temporary = tempfile::tempdir()?;
                let mut destination = PagedBrain::open_library(&live, temporary.path())
                    .map_err(anyhow::Error::msg)?;
                let date = chrono::Local::now().date_naive();
                let today = destination.ensure_today(date).map_err(anyhow::Error::msg)?;
                let note = destination
                    .create_note_with_text(
                        Place {
                            parent: Some(today),
                            after: None,
                        },
                        &text,
                    )
                    .map_err(anyhow::Error::msg)?;
                println!(
                    "Recovered the note's text to Today as {}.",
                    note.external_id()
                );
            }
        }
        ("list", _) => {
            let snapshot = source.project().map_err(anyhow::Error::msg)?;
            let mut visit: Vec<_> = snapshot
                .children(None)
                .into_iter()
                .rev()
                .map(|node| (node, 0))
                .collect();
            while let Some((node, depth)) = visit.pop() {
                let title = snapshot
                    .body(node)
                    .filter(|text| !text.is_empty())
                    .unwrap_or_else(|| node.external_id());
                println!(
                    "{}{}  {}",
                    "  ".repeat(depth),
                    node.external_id(),
                    title.lines().next().unwrap_or("")
                );
                visit.extend(
                    snapshot
                        .children(Some(node))
                        .into_iter()
                        .rev()
                        .map(|node| (node, depth + 1)),
                );
            }
        }
        _ => bail!("{help}"),
    }
    Ok(())
}

fn backup_command(mut args: impl Iterator<Item = String>) -> Result<()> {
    use crate::backup_service::{self, Request};
    let usage = "grimoire wros backup status|list|unlock|create REPOSITORY|connect REPOSITORY KEY_FILE|snapshot PROJECT|queue PROJECT|run-queue|clear-queue|restore SNAPSHOT NEW_FOLDER|export-key NEW_FILE|check-google|disconnect-google";
    let mut next = || args.next().ok_or_else(|| anyhow::anyhow!(usage));
    let request = match next()?.as_str() {
        "status" => Request::Status,
        "list" => Request::List,
        "unlock" => Request::Unlock,
        "create" => Request::Init {
            repository: next()?,
        },
        "connect" => Request::Connect {
            repository: next()?,
            key: next()?,
        },
        "snapshot" => Request::Backup { project: next()? },
        "queue" => Request::Queue { project: next()? },
        "run-queue" => Request::RunQueue,
        "clear-queue" => Request::ClearQueue,
        "restore" => Request::Restore {
            snapshot: next()?,
            destination: next()?,
            project: None,
            settings: false,
        },
        "export-key" => Request::ExportKey {
            destination: next()?,
        },
        "check-google" => Request::CheckGoogle,
        "disconnect-google" => Request::DisconnectGoogle,
        _ => bail!(usage),
    };
    if args.next().is_some() {
        bail!(usage);
    }
    let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    #[cfg(target_os = "linux")]
    let signals = [libc::SIGINT, libc::SIGTERM]
        .into_iter()
        .map(|signal| signal_hook::flag::register(signal, cancelled.clone()))
        .collect::<std::io::Result<Vec<_>>>()?;
    let outcome = backup_service::execute(&request, &cancelled);
    #[cfg(target_os = "linux")]
    for signal in signals {
        signal_hook::low_level::unregister(signal);
    }
    let status = outcome.map_err(anyhow::Error::msg)?;
    println!("{}", serde_json::to_string_pretty(&status)?);
    Ok(())
}

/// Explicit read-only command: never discovers a novel, runs a shell, saves a
/// result/profile, or enables any model without the separate named flag.
fn prose_command(mut args: impl Iterator<Item = String>) -> Result<()> {
    use grimoire_core::{
        diagnostics::{Profile, Snapshot, SourceRole, SourceUnit},
        prose_metrics, prose_tools,
    };
    use std::{
        fs::File,
        io::Read,
        sync::{Arc, atomic::AtomicBool},
    };
    let path = args
        .next()
        .map(PathBuf::from)
        .ok_or_else(|| anyhow::anyhow!("supply one UTF-8 Markdown file"))?;
    let mut engine = "native".to_owned();
    let mut permit_model = false;
    let mut options = prose_metrics::Options::default();
    options.analysis.profile = Profile::Revision;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--engine" => {
                engine = args
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("supply native, proselint or nabokov"))?
            }
            "--allow-model" => permit_model = true,
            "--include-dialogue-style" => options.analysis.relaxed_dialogue = false,
            "--include-footnotes" => options.analysis.include_footnotes = true,
            "--preset" => {
                options.preset = match args.next().as_deref() {
                    Some("general") => prose_metrics::FictionPreset::General,
                    Some("accessible") => prose_metrics::FictionPreset::Accessible,
                    Some("experimental") => prose_metrics::FictionPreset::Experimental,
                    _ => bail!("unknown/missing fiction preset"),
                }
            }
            _ => bail!("unknown prose option {arg}"),
        }
    }
    if !matches!(engine.as_str(), "native" | "proselint" | "nabokov") {
        bail!("unsupported prose engine; only the pinned adapter contracts are accepted")
    }
    if engine == "nabokov" && !permit_model {
        bail!(
            "Nabokov uses a trained local spaCy model. Explicit --allow-model permits ONE run on this file; nothing downloaded or enabled live."
        )
    }
    let file = File::open(&path)?;
    if !file.metadata()?.is_file() {
        bail!("prose input must be a regular file")
    }
    let mut text = String::new();
    file.take((grimoire_core::diagnostics::MAX_SOURCE_BYTES + 1) as u64)
        .read_to_string(&mut text)?;
    let document = path
        .file_name()
        .ok_or_else(|| anyhow::anyhow!("missing source filename"))?;
    let source = Snapshot::new(
        std::path::Path::new(document),
        SourceUnit::MarkdownFile,
        SourceRole::Manuscript,
        1,
        text,
    )?;
    let (status, findings, metrics, omitted, elapsed, peak, notice) = if engine == "native" {
        let report = prose_metrics::analyze(source.clone(), options)?;
        (
            format!("{:?}", report.status).to_lowercase(),
            report.findings,
            Some(report.metrics),
            report.omitted,
            report.elapsed_ms,
            0,
            "Local native advisory analysis; no automatic changes".to_owned(),
        )
    } else {
        let which = if engine == "nabokov" {
            prose_tools::Engine::Nabokov
        } else {
            prose_tools::Engine::Proselint
        };
        let permission =
            permit_model.then(|| prose_tools::ModelPermit::allow_once(&source, &options));
        let report = prose_tools::analyze(
            source.clone(),
            &options,
            which,
            &prose_tools::Runtime {
                python: grimoire_core::env_setting("TOOLS_PYTHON")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from(wros_sys::paths::TOOLS_PYTHON)),
                wall_ms: prose_tools::MAX_WALL_MS,
            },
            permission.as_ref(),
            Arc::new(AtomicBool::new(false)),
        )?;
        (
            serde_json::to_value(report.status)?
                .as_str()
                .unwrap_or("failed")
                .to_owned(),
            report.findings,
            None,
            report.omitted,
            report.elapsed_ms,
            report.peak_rss_kib,
            report.notice,
        )
    };
    let rows:Vec<_>=findings.iter().map(|d|serde_json::json!({"engine":d.rule.engine,"version":d.rule.version,"rule":d.rule.rule,"category":d.category,"severity":d.severity,"context":d.context,"utf8_bytes":d.span,"scalar_start":source.point(d.span.start),"scalar_end":source.point(d.span.end),"expected":d.expected,"message":d.message,"alternatives":d.replacements.iter().map(|r|serde_json::json!({"text":r.text,"source_safe":r.source_safe})).collect::<Vec<_>>()})).collect();
    println!(
        "{}",
        serde_json::to_string_pretty(
            &serde_json::json!({"schema":1,"engine":engine,"source_unit":"markdown-file","source_sha256":source.stamp.sha256,"status":status,"notice":notice,"metrics":metrics,"findings":rows,"omitted":omitted,"elapsed_ms":elapsed,"child_peak_rss_kib":peak,"interpretation":"Local advisory patterns only. Analysis words are not ledger word units; readability is approximate English, not literary quality or authorship evidence."})
        )?
    );
    if status != "complete" {
        bail!("prose engine did not complete; result is not a clean check: {status}")
    }
    Ok(())
}

fn read_audit_text(path: &std::path::Path) -> Result<String> {
    use std::io::Read;
    anyhow::ensure!(
        std::fs::symlink_metadata(path)?.is_file(),
        "audit input must be an ordinary file"
    );
    let file = std::fs::File::open(path)?;
    anyhow::ensure!(
        file.metadata()?.is_file(),
        "audit input must be a regular file"
    );
    let mut text = String::new();
    file.take(2 * 1024 * 1024 + 1).read_to_string(&mut text)?;
    anyhow::ensure!(text.len() <= 2 * 1024 * 1024, "audit source exceeds 2 MiB");
    Ok(text)
}
