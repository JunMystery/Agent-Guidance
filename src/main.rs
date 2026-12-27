use anyhow::Result;
use std::env;
use tracing::info;
use tracing_subscriber::EnvFilter;

mod catalog;
mod cli;
mod client;
mod config;
mod context;
mod daemon;
mod dashboard;
mod mcp;
mod ml;
mod optimizer;

use mcp::config::{run_setup, run_uninstall, run_upgrade, run_verify_setup};
use ml::embeddings::generate_precomputed_cache;

#[tokio::main]
async fn main() -> Result<()> {
    crate::mcp::mcp_logger::init_mcp_logger();
    let max_threads = std::env::var("AGENT_GUIDANCE_MAX_THREADS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(4);
    let _ = rayon::ThreadPoolBuilder::new()
        .num_threads(max_threads)
        .thread_name(|i| format!("ag-worker-{i}"))
        .build_global();
    // Handle flags that don't need logging
    let args: Vec<String> = env::args().collect();
    if args.contains(&"--version".to_string()) || args.contains(&"-v".to_string()) {
        println!("agent-guidance {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if args.contains(&"--fingerprint".to_string()) || args.contains(&"--verify-signature".to_string()) {
        if let Some(fp) = mcp::fingerprint::BinaryFingerprint::current() {
            fp.print_report();
        } else {
            eprintln!("Error: Unable to resolve executable binary path.");
        }
        return Ok(());
    }
    if args.contains(&"--help".to_string()) || args.contains(&"-h".to_string()) {
        println!("Agent Guidance MCP Server & CLI Tool v{}", env!("CARGO_PKG_VERSION"));
        println!("Usage: agent-guidance [OPTIONS]");
        println!();
        println!("Options:");
        println!("  --fingerprint       Print binary provenance, SHA-256 hash, and signature report");
        println!("  --verify-signature  Alias for --fingerprint");
        println!("  --setup             Install and configure MCP server across all IDE clients");
        println!("  --verify-setup      Verify MCP configuration paths in all IDE clients");
        println!("  --upgrade           Download and install latest release package, update IDE configs");
        println!("  --self-update       Alias for --upgrade");
        println!("  --dashboard         Start real-time web usage dashboard at http://127.0.0.1:11997");
        println!("  --port, --dashboard-port <PORT> Custom dashboard port (default: 11997)");
        println!("  --server            Start remote ML worker daemon (default: http://127.0.0.1:11998)");
        println!("  --worker-port <PORT> Custom ML worker port (default: 11998)");
        println!("  --bind <ADDR>       Network bind address (e.g. 0.0.0.0 or 127.0.0.1)");
        println!("  --api-key <KEY>     Bearer authentication token for remote worker");
        println!("  --setup-server      Interactive CLI setup wizard for remote ML worker");
        println!("  --project <PATH>    Filter dashboard to a specific project path or name");
        println!("  --set-server <URL>  Configure remote ML worker endpoint (or 'local' for standalone)");
        println!("  --test-server       Test connection and ping latency to remote ML worker");
        println!("  --stats, --status   Display client mode, system telemetry, and remote skill stats");
        println!("  --prune-missing     Prune deleted/moved projects from usage tracking registry");
        println!("  --cleanup           Auto-clean expired logs, prune dead projects, and vacuum DB");
        println!("  --check             Run project-adaptive AST quality & test-safety CI guard (--strict)");
        println!("  --benchmark         Measure FTS5 search latency and SQLite fragmentation");
        println!("  --sync-rules        Check or sync GEMINI.md and CLAUDE.md from canonical AGENTS.md (--check)");
        println!("  --delete-skill <N..> Delete skill(s) and compact semantic vector bundle");
        println!("  --retention-days <N> Retention window in days for detail logs (default: 7)");
        println!("  --reindex           Reindex code graph and update GraphRAG communities for project");
        println!("  --reindex-skills    Precompute and build rich semantic vector index for all skills");
        println!("  --download-models   Download lightweight Int8 ONNX ML models without modifying IDE configs");
        println!("  --setup-runtime     Download & verify ONNX Runtime shared library (--force, --cpu-only, --url, --sha256)");
        println!("  --build-manifest    Build semantic skill index manifest without embedding computation");
        println!("  --session-start     Initialize session, pass priority gate, and output status JSON");
        println!("  --re-gate           Alias for --session-start");
        println!("  --daemon, --force-daemon  Run in shared background daemon mode");
        println!("  --proxy, --force-client   Run in client proxy mode connecting to existing daemon");
        println!("  --stdio             Run direct MCP JSON-RPC over stdio without daemon proxy");
        println!("  --uninstall         Remove MCP server configurations from all IDE clients");
        println!("  --help, -h          Print this help message");
        println!();
        println!("When run without flags, agent-guidance runs as an MCP JSON-RPC server on stdio.");
        return Ok(());
    }

    if cli::handle_cli_commands(&args)? {
        crate::mcp::db::logger::flush_usage_logs();
        return Ok(());
    }

    if args.contains(&"--prune-missing".to_string()) {
        let db_path = crate::mcp::db::get_db_path();
        let count = dashboard::projects::prune_missing_projects(&db_path)?;
        println!("[OK] Pruned {} missing/deleted projects from registry.", count);
        if !args.contains(&"--dashboard".to_string()) {
            return Ok(());
        }
    }

    let dashboard_port = cli::dashboard_port_flag(&args)?;

    let proj_arg = cli::flag_value(&args, &["--project", "-p"])?;

    if args.contains(&"--dashboard".to_string()) {
        dashboard::run_dashboard_server(dashboard_port, proj_arg)?;
        return Ok(());
    }

    if args.contains(&"--reindex".to_string()) {
        let proj = proj_arg
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
        println!("Reindexing code graph for project: {}", proj.display());
        let mut indexer = context::indexer::IncrementalIndexer::new(&proj)?;
        let report = indexer.full_index()?;
        println!("[OK] Full Index Complete in {} ms:", report.duration_ms);
        println!("  - Files scanned: {}", report.files_scanned);
        println!("  - Files indexed: {}", report.files_indexed);
        println!("  - Files skipped: {}", report.files_skipped);
        println!("  - Symbols extracted: {}", report.symbols_extracted);
        println!("  - Edges created: {}", report.edges_created);
        let _ = indexer.update_graph_rag("Auto");
        println!("  - Communities refreshed: .agent-context/communities.json");
        return Ok(());
    }

    if args.contains(&"--setup".to_string()) {
        let target_bin = mcp::config::upgrade::get_target_bin_path()?;
        run_setup(&target_bin)?;
        println!("Agent Guidance Rust MCP server configured in all IDE clients successfully!");
        return Ok(());
    }

    if args.contains(&"--upgrade".to_string()) || args.contains(&"--self-update".to_string()) {
        run_upgrade()?;
        return Ok(());
    }

    if args.contains(&"--verify-setup".to_string()) {
        let exe_path = env::current_exe()?;
        let target_bin = mcp::config::upgrade::get_target_bin_path()?;
        let verify_bin = if target_bin.exists() {
            if exe_path != target_bin {
                println!(
                    "Note: Running binary '{}' differs from installed target '{}'; verifying installed target.",
                    exe_path.display(),
                    target_bin.display()
                );
            }
            target_bin
        } else {
            exe_path
        };
        run_verify_setup(&verify_bin)?;
        return Ok(());
    }

    if args.contains(&"--uninstall".to_string()) {
        run_uninstall()?;
        println!("Agent Guidance Rust MCP server uninstalled from all IDE clients successfully!");
        return Ok(());
    }

    if args.contains(&"--download-models".to_string()) {
        println!("Downloading lightweight Int8 ONNX ML models...");
        crate::ml::download_models()?;
        return Ok(());
    }

    if args.contains(&"--build-manifest".to_string()) {
        println!("Building semantic skill index manifest...");
        crate::ml::embeddings::precomputed::generate_manifest_only()?;
        return Ok(());
    }

    if args.contains(&"--reindex-skills".to_string()) {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(EnvFilter::new("info"))
            .with_writer(std::io::stderr)
            .try_init();
        let start = std::time::Instant::now();
        println!("============================================================");
        println!("  Agent Guidance — Semantic Skill Indexer & RAG DB Builder  ");
        println!("============================================================");
        generate_precomputed_cache()?;
        let elapsed = start.elapsed();
        println!();
        println!("[OK] Semantic skill indexing complete in {:.2?}", elapsed);
        println!("[OK] Vector database and manifest saved to ~/.agent-guidance/");
        return Ok(());
    }


    if args.contains(&"--session-start".to_string()) || args.contains(&"--re-gate".to_string()) {
        let mut state = mcp::state::ServerState::new();
        state.priority_gate_pass();
        let freshness = state.session_freshness_note();
        let mut msg =
            "agent-guidance session started. Priority gate passed and sentinel file created."
                .to_string();
        if let Some(note) = freshness {
            msg.push_str(&format!(" {}", note));
        }
        let json_payload = serde_json::json!({
            "priority": "INFO",
            "message": msg
        });
        println!("{}", serde_json::to_string(&json_payload)?);
        return Ok(());
    }

    // Initialize logging to stderr (never stdout to avoid corrupting MCP JSON-RPC protocol)
    let _ = tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env().add_directive("info".parse()?))
        .with_writer(std::io::stderr)
        .try_init();

    let is_mcp_server_mode = args.len() == 1
        || args.contains(&"--daemon".to_string())
        || args.contains(&"--force-daemon".to_string())
        || args.contains(&"--proxy".to_string())
        || args.contains(&"--force-client".to_string())
        || args.contains(&"--stdio".to_string());

    if !is_mcp_server_mode {
        eprintln!("Unknown argument(s): {:?}", &args[1..]);
        eprintln!("Run 'agent-guidance --help' for usage.");
        std::process::exit(1);
    }

    info!(
        "Starting Agent Guidance MCP Rust Server v{}",
        env!("CARGO_PKG_VERSION")
    );

    if args.contains(&"--daemon".to_string()) || args.contains(&"--force-daemon".to_string()) {
        daemon::server::daemon_main(dashboard_port, proj_arg).await;
        return Ok(());
    }
    if args.contains(&"--proxy".to_string()) || args.contains(&"--force-client".to_string()) {
        if !daemon::try_proxy_mode().await {
            eprintln!("Daemon proxy mode failed or disconnected.");
            std::process::exit(1);
        }
        return Ok(());
    }
    if args.contains(&"--stdio".to_string()) {
        daemon::handle_mcp_lines(tokio::io::stdin(), tokio::io::stdout()).await;
        return Ok(());
    }

    // Auto-Negotiation for Zero-Friction Singleton Shared Daemon Architecture:
    // 1. Transparently proxy to an existing shared daemon instance or auto-spawn a detached one
    match daemon::proxy::run_proxy_session().await {
        daemon::proxy::ProxyOutcome::CleanEof => return Ok(()),
        daemon::proxy::ProxyOutcome::DisconnectedMidSession => {
            tracing::error!("Background daemon disconnected mid-session and reconnect failed.");
            std::process::exit(1);
        }
        daemon::proxy::ProxyOutcome::InitialConnectFailed => {
            // 2. Fallback: if proxy mode could not connect or spawn daemon initially, run direct stdio server
            tracing::warn!("Could not connect to shared daemon — falling back to direct stdio server.");
            daemon::handle_mcp_lines(tokio::io::stdin(), tokio::io::stdout()).await;
        }
    }
    Ok(())
}
