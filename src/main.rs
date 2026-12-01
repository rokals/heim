use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::prelude::*;

// Deux threads suffisent largement pour une maison, et gardent la mémoire basse sur un Pi Zero 2 W.
#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> anyhow::Result<()> {
    // Avertissements et erreurs aussi dans data/heim.log : ils survivent à un redémarrage.
    let dir = std::path::PathBuf::from(
        std::env::var("HEIM_DATA_DIR").unwrap_or_else(|_| "./data".into()),
    );
    let _ = std::fs::create_dir_all(&dir);
    let file = heim::filelog::FileLog::new(&dir);
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .with_target(false)
                .with_filter(
                    EnvFilter::try_from_default_env()
                        .unwrap_or_else(|_| EnvFilter::new("heim=info,warn")),
                ),
        )
        .with(
            tracing_subscriber::fmt::layer()
                .with_target(false)
                .with_ansi(false)
                .with_writer(file)
                .with_filter(LevelFilter::WARN),
        )
        .init();
    // Un plantage laisse une trace lisible au redémarrage.
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tracing::error!("plantage : {info}");
        default(info);
    }));
    tracing::warn!("Heim {} démarre", env!("CARGO_PKG_VERSION"));

    let config = heim::Config::from_env()?;
    heim::run(config).await
}
