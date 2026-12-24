use anyhow::Context;
use clap::Parser;
use phoniquiti::control::{self, Commander, Controls};
use phoniquiti::speedtest::{self, SpeedTests};
use phoniquiti::{api, config, demo, history::History, netguard, poll, router, store::Store, version::VERSION};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::watch;

/// A dashboard for the NETGEAR Orbi Pro WiFi 6.
#[derive(Parser)]
#[command(version = VERSION)]
struct Args {
    #[arg(long, default_value = "/etc/phoniquiti/config.toml")]
    config: PathBuf,
    /// Show a fictional network. Needs no router and saves nothing.
    #[arg(long)]
    demo: bool,
    /// Override the port.
    #[arg(long)]
    port: Option<u16>,
    /// Check the settings and stop.
    #[arg(long)]
    check: bool,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    let args = Args::parse();
    let mut cfg = if args.demo { config::Config::demo() } else { config::Config::load(&args.config)? };
    if let Some(p) = args.port {
        cfg.server.port = p;
    }
    let aliases = match &cfg.aliases_file {
        Some(p) => config::load_aliases(p)?,
        None => Default::default(),
    };
    let bind: IpAddr = cfg.server.bind.parse().context("server.bind must be an IP address")?;
    netguard::Guard::new(&cfg.server)?;
    if args.check {
        println!("settings are fine");
        return Ok(());
    }

    let store = Arc::new(Store::open(&cfg.history.database)?);
    let now = chrono::Utc::now().timestamp();
    if args.demo {
        demo::seed_history(store.as_ref(), now)?;
        speedtest::seed_demo(&store, now)?;
    }
    let engine = poll::Engine::new(&cfg, aliases, store.clone() as Arc<dyn History>, args.demo);
    let (tx, rx) = watch::channel(Arc::new(engine.empty(now)));
    let speed = SpeedTests::start(cfg.speedtest.clone(), store.clone(), rx.clone(), args.demo);
    let commander: Arc<dyn Commander> = Arc::new(control::Nobody);
    let controls = Controls::start(cfg.controls, commander, store.clone(), rx.clone());
    let server = Arc::new(cfg.server.clone());
    let app = api::router(api::AppState { live: rx, store: store.clone(), server, speed, controls })?;

    let addr = SocketAddr::new(bind, cfg.server.port);
    let listener = tokio::net::TcpListener::bind(addr).await.with_context(|| format!("cannot listen on {addr}"))?;
    tracing::info!("Phoniquiti {VERSION} on http://{addr}{}", if args.demo { " (demo network)" } else { "" });

    let interval = cfg.router.poll_interval_s;
    if args.demo {
        tokio::spawn(poll::run(demo::DemoSource::new(now), engine, interval, tx));
    } else {
        tokio::spawn(poll::run(router::RouterLink::new(&cfg)?, engine, interval, tx));
        let keep = cfg.history.keep_days;
        tokio::spawn(async move {
            loop {
                if let Err(e) = store.prune(chrono::Utc::now().timestamp(), keep) {
                    tracing::warn!("could not clear old history: {e:#}");
                }
                tokio::time::sleep(std::time::Duration::from_secs(6 * 3600)).await;
            }
        });
    }
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
