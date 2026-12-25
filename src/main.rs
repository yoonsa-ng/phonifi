use anyhow::Context;
use clap::{Parser, Subcommand};
use phoniquiti::control::{Commander, Controls};
use phoniquiti::extras::Extras;
use phoniquiti::internet::InternetWatch;
use phoniquiti::probe::{self, Probes};
use phoniquiti::speedtest::{self, SpeedTests};
use phoniquiti::{
    api, config, demo, discover, history::History, linespeed, netguard, poll, router, store::Store, version::VERSION,
};
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use tokio::sync::watch;

/// A dashboard for the NETGEAR Orbi Pro WiFi 6.
#[derive(Parser)]
#[command(version = VERSION, disable_help_subcommand = true)]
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
    #[command(subcommand)]
    helper: Option<Helper>,
}

#[derive(Subcommand)]
enum Helper {
    /// For systemd, not for people: one job for the dashboard. The request
    /// comes from stdin, the answer goes to stdout.
    #[command(hide = true)]
    Probe { job: probe::Job },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    if let Some(Helper::Probe { job }) = args.helper {
        return probe::run(job);
    }
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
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
        demo::seed_labels(&store, now)?;
        speedtest::seed_demo(&store, now)?;
        linespeed::seed_demo(&store, now)?;
    }
    let mut engine = poll::Engine::new(&cfg, aliases, store.clone() as Arc<dyn History>, args.demo);
    if args.demo {
        engine.listen_to(watch::channel(Arc::new(demo::announcements())).1);
    } else if cfg.identify.ask_devices {
        engine.listen_to(discover::start(cfg.router.host.clone()));
    }
    let (tx, rx) = watch::channel(Arc::new(engine.empty(now)));
    let speed = SpeedTests::start(cfg.speedtest.clone(), store.clone(), rx.clone(), args.demo);
    let interval = cfg.router.poll_interval_s;
    let mut made_up = None;
    let (poller, commander): (Pin<Box<dyn Future<Output = ()> + Send>>, Arc<dyn Commander>) = if args.demo {
        let source = demo::DemoSource::new(now);
        let commander = Arc::new(source.commander());
        made_up = Some(source.internet());
        (Box::pin(poll::run(source, engine, interval, tx)), commander)
    } else {
        let link = router::RouterLink::new(&cfg)?;
        let commander = Arc::new(link.commander());
        (Box::pin(poll::run(link, engine, interval, tx)), commander)
    };
    let internet = InternetWatch::start(cfg.internet.clone(), store.clone(), rx.clone(), made_up);
    let probes = Probes::start(&cfg, &store, &rx, &speed, &internet, args.demo);
    let controls = Controls::start(cfg.controls, commander, store.clone(), rx.clone());
    let extras = Extras::new(cfg.extras.clone(), &cfg.history.database, args.demo);
    let server = Arc::new(cfg.server.clone());
    let state = api::AppState { live: rx, store: store.clone(), server, speed, internet, controls, extras, probes };
    let app = api::router(state)?;

    let addr = SocketAddr::new(bind, cfg.server.port);
    let listener = tokio::net::TcpListener::bind(addr).await.with_context(|| format!("cannot listen on {addr}"))?;
    tracing::info!("Phoniquiti {VERSION} on http://{addr}{}", if args.demo { " (demo network)" } else { "" });

    tokio::spawn(poller);
    if !args.demo {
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
