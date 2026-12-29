use crate::{
    cli::{Arguments, Mode},
    config::{Config, Server},
    diagnostics::context,
};
use axum_server::{Handle, tls_rustls::RustlsConfig};
use ruphish_adapters::{database, tls};
use std::{
    net::{SocketAddr, TcpListener},
    path::Path,
    time::Duration,
};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

pub(crate) type Error = Box<dyn std::error::Error + Send + Sync>;
const START_TIMEOUT: Duration = Duration::from_secs(15);
const DRAIN_TIMEOUT: Duration = Duration::from_secs(10);
/// Webhooks delivered at the same time.
const WEBHOOK_SLOTS: usize = 4;
/// How long finished webhook and mailbox work waits before looking for more.
const INTEGRATION_PAUSE: Duration = Duration::from_secs(2);

pub(crate) async fn run(arguments: Arguments, config: Config) -> Result<(), Error> {
    let _logging = crate::logging::setup(&config.logging)
        .map_err(|error| context("Open application log", error))?;
    let result = start(arguments, config).await;
    if result.is_err() {
        if let Some(error) = result
            .as_ref()
            .err()
            .and_then(|error| error.downcast_ref::<crate::diagnostics::Failure>())
        {
            tracing::error!(%error, "application_failed");
        } else {
            tracing::error!("application_failed");
        }
    }
    result
}

async fn start(arguments: Arguments, config: Config) -> Result<(), Error> {
    // Install handlers before any readiness output or asynchronous startup work.
    let termination =
        Termination::new().map_err(|error| context("Install shutdown handlers", error))?;
    // Only selected listeners require assets/certificates. An inactive listener's
    // settings are retained but cannot accidentally bind a port or create files.
    let admin_router = if arguments.mode.admin() {
        Some(admin_assets().map_err(|error| {
            context(
                "Load administration assets; rebuild with Trunk if missing or stale",
                error,
            )
        })?)
    } else {
        None
    };
    let public_assets = if arguments.mode.phish() {
        ruphish_http::assets::public::Assets::load(Path::new("static/endpoint"))
            .map_err(|error| context("Load public assets", error))?
    } else {
        Default::default()
    };
    let admin_listener = if arguments.mode.admin() {
        Some(bind(&config.admin.listen_url).await.map_err(|error| {
            context(
                "Bind administration listener (admin_server.listen_url)",
                error,
            )
        })?)
    } else {
        None
    };
    let phish_listener =
        if arguments.mode.phish() {
            Some(bind(&config.phish.listen_url).await.map_err(|error| {
                context("Bind public listener (phish_server.listen_url)", error)
            })?)
        } else {
            None
        };
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let admin_tls = if arguments.mode.admin() {
        prepare_tls(&config.admin)
            .await
            .map_err(|error| context("Prepare administration TLS certificate/key", error))?
    } else {
        None
    };
    let phish_tls = if arguments.mode.phish() {
        prepare_tls(&config.phish)
            .await
            .map_err(|error| context("Prepare public TLS certificate/key", error))?
    } else {
        None
    };
    let domain_verifier =
        ruphish_adapters::domain_verification::DnsHttps::new(config.domain_verification.clone())
            .map_err(|error| context("Configure domain verification", error))?;
    let policy = ruphish_adapters::outbound::Policy::new(&config.admin.allowed_internal_hosts)
        .map_err(|error| context("Configure outbound connection policy", error))?;
    let database = database::open(config.database()?, policy.clone())
        .await
        .map_err(|error| context("Open or upgrade database", error))?;
    let health = ruphish_application::health::Service::new(database.health());
    if database.has_recovery_backup() {
        tracing::info!(
            "database_backup_verified; recovery backup may contain legacy captured credentials; protect or retire it under your retention policy"
        );
    }
    let result = async {
        let password = environment("GOPHISH_INITIAL_ADMIN_PASSWORD")?;
        let supplied = password.as_ref().is_some_and(|value| !value.is_empty());
        let credential = database.bootstrap(password, environment("GOPHISH_INITIAL_ADMIN_API_TOKEN")?).await
            .map_err(|error| context("Initialize administrator account", error))?;
        if let Some(password) = credential {
            if supplied { eprintln!("Initial administrator password set from GOPHISH_INITIAL_ADMIN_PASSWORD."); }
            else {
                // Deliberate operator delivery, including non-TTY Docker output. Do not
                // send this through tracing or echo supplied credentials/API tokens.
                eprintln!("Initial administrator: admin\nTemporary password: {password}\nChange this password at first login.");
            }
        }
        if config.contact_address.is_empty() { tracing::warn!("No contact_address configured"); }
        let integrations=database.integrations();
        let campaigns=database.campaigns();
        let domains=database.domains();
        let domain_worker=crate::workers::domain_verification::Worker { domains:domains.clone(),verifier:std::sync::Arc::new(domain_verifier) };
        let schedule = crate::workers::campaign_schedule::Worker { campaigns: campaigns.clone() };
        // Deadlines that passed while the server was down apply before any request is served.
        schedule.complete_due().await.map_err(|error| context("Complete overdue campaigns", error))?;
        let smtp=std::sync::Arc::new(ruphish_adapters::smtp::Smtp::new(policy.clone(),config.contact_address.clone()));
        let worker=if arguments.mode.admin() && !arguments.disable_mailer {Some(crate::workers::delivery::Worker {queue:campaigns.clone(),smtp:smtp.clone(),interval:config.smtp.send_interval()})} else {None};
        tracing::info!(mailer_requested = worker.is_some(), "campaign_worker_configured");
        let previews: std::sync::Arc<dyn ruphish_application::delivery::Previews> = database.previews();
        let public_router = ruphish_http::interactions::router(ruphish_http::interactions::Services{assets:public_assets,domains:domains.clone(),interactions:database.interactions(),previews:previews.clone(),tls:config.phish.use_tls,trusted_proxies:config.domain_verification.trusted_proxies.clone(),contact:config.contact_address.clone()});
        let admin_router = if let Some(assets) = admin_router {
            let sessions = database.sessions();
            sessions.cleanup().await.map_err(|error| context("Clean up expired sessions", error))?;
            let key = sessions.cookie_key().await.map_err(|error| context("Initialize session signing key", error))?;
            let service = ruphish_application::auth::Service::new(
                database.accounts(),
                std::sync::Arc::new(ruphish_adapters::password_worker::PasswordWorker::default()),
            );
            let resources = ruphish_application::resources::Service::new(database.resources(), std::sync::Arc::new(ruphish_adapters::resources::Validate), std::sync::Arc::new(ruphish_adapters::imports::Tools {policy:policy.clone()}), database.content_work());
            let profile_tests = ruphish_application::profile_diagnostics::Service::new(database.profile_tests(),smtp.clone(),smtp.clone(),smtp.clone(),database.content_work());
            let delivery = ruphish_application::delivery::Service::new(service.clone(),resources.clone(),smtp,previews);
            Some(ruphish_http::auth::router(assets, ruphish_http::auth::Services {settings:database.settings(),integrations:integrations.clone(),reporting:database.reporting(),overview:database.overview(),accounts:service,resources,delivery,profile_tests,campaigns,domains,mailer_enabled:!arguments.disable_mailer}, sessions, &key, config.admin.use_tls, config.admin.trusted_origins.clone(), config.admin.csrf_key.clone()))
        } else { None };
        let probes = ruphish_http::health::router(health.clone());
        let admin_router = admin_router.map(|router| router.merge(probes.clone()));
        let public_router = public_router.merge(probes);
        supervise(arguments.mode, admin_listener, phish_listener, admin_tls, phish_tls, RuntimeServices {admin:admin_router,public:public_router,mailer:worker,schedule,domains:domain_worker,integrations,health}, termination).await.map_err(|error| context("Run listeners and background workers", error))
    }.await;
    // Both normal and failing server lifecycles close the pool before returning.
    tokio::time::timeout(DRAIN_TIMEOUT, database.close())
        .await
        .map_err(|_| {
            context(
                "Drain database connections",
                std::io::Error::new(std::io::ErrorKind::TimedOut, "Database shutdown timed out"),
            )
        })?;
    result?;
    tracing::info!("shutdown_complete");
    Ok(())
}

fn environment(name: &str) -> Result<Option<String>, Error> {
    match std::env::var(name) {
        Ok(value) => Ok(Some(value)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => Err(context(
            "Read bootstrap environment; values must be Unicode",
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("{name} must contain valid Unicode"),
            ),
        )),
    }
}

async fn bind(address: &str) -> Result<TcpListener, std::io::Error> {
    if address.is_empty() || address.starts_with(':') {
        let port = if address.is_empty() {
            80
        } else {
            address[1..]
                .parse::<u16>()
                .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidInput, error))?
        };
        return wildcard(port);
    }
    let listener = tokio::time::timeout(START_TIMEOUT, tokio::net::TcpListener::bind(&address))
        .await
        .map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "Listener address resolution/bind timed out",
            )
        })??;
    listener.into_std()
}

fn wildcard(port: u16) -> Result<TcpListener, std::io::Error> {
    use socket2::{Domain, Protocol, Socket, Type};
    let (socket, address) = match Socket::new(Domain::IPV6, Type::STREAM, Some(Protocol::TCP))
        .and_then(|socket| {
            socket.set_only_v6(false)?;
            Ok(socket)
        }) {
        Ok(socket) => (socket, SocketAddr::from(([0u16; 8], port))),
        Err(_) => (
            Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?,
            SocketAddr::from(([0u8; 4], port)),
        ),
    };
    #[cfg(unix)]
    socket.set_reuse_address(true)?;
    socket.set_nonblocking(true)?;
    socket.bind(&address.into())?;
    socket.listen(1024)?;
    Ok(socket.into())
}

async fn prepare_tls(server: &Server) -> Result<Option<RustlsConfig>, Error> {
    if !server.use_tls {
        return Ok(None);
    }
    let hostname = server
        .listen_url
        .rsplit_once(':')
        .map(|(host, _)| host.trim_matches(['[', ']']))
        .unwrap_or("localhost")
        .to_owned();
    let cert = server.cert_path.clone();
    let key = server.key_path.clone();
    let material =
        tokio::task::spawn_blocking(move || tls::load_or_generate(&cert, &key, &hostname))
            .await??;
    Ok(Some(
        RustlsConfig::from_pem(material.certificate, material.key).await?,
    ))
}

struct RuntimeServices {
    admin: Option<axum::Router>,
    public: axum::Router,
    mailer: Option<crate::workers::delivery::Worker>,
    schedule: crate::workers::campaign_schedule::Worker,
    domains: crate::workers::domain_verification::Worker,
    integrations: std::sync::Arc<dyn ruphish_application::integrations::Worker>,
    health: ruphish_application::health::Service,
}

/// Work on due webhooks or mailboxes until shutdown, pausing whenever nothing is left or
/// storage fails.
async fn integrate(
    integrations: std::sync::Arc<dyn ruphish_application::integrations::Worker>,
    mailbox: bool,
    stop: CancellationToken,
) -> Result<(), std::io::Error> {
    let work = async {
        loop {
            let outcome = if mailbox {
                integrations.poll_mailboxes().await
            } else {
                integrations.deliver_webhooks().await
            };
            if outcome.is_err() {
                tracing::warn!(mailbox, "integration_batch_failed");
            }
            tokio::time::sleep(INTEGRATION_PAUSE).await;
        }
    };
    tokio::select! {
        biased;
        () = stop.cancelled() => Ok(()),
        () = work => Ok(()),
    }
}

async fn supervise(
    mode: Mode,
    admin: Option<TcpListener>,
    phish: Option<TcpListener>,
    admin_tls: Option<RustlsConfig>,
    phish_tls: Option<RustlsConfig>,
    services: RuntimeServices,
    mut termination: Termination,
) -> Result<(), Error> {
    let cancellation = CancellationToken::new();
    let mut tasks = JoinSet::new();
    let mut handles = Vec::new();
    let mut addresses = std::collections::BTreeMap::new();
    if let (Some(listener), Some(router)) = (admin, services.admin) {
        addresses.insert("admin", listener.local_addr()?.to_string());
        let handle = Handle::new();
        tasks.spawn(serve(
            listener,
            admin_tls,
            router,
            handle.clone(),
            cancellation.clone(),
        ));
        handles.push(handle);
    }
    if let Some(listener) = phish {
        addresses.insert("phish", listener.local_addr()?.to_string());
        let handle = Handle::new();
        tasks.spawn(serve(
            listener,
            phish_tls,
            services.public,
            handle.clone(),
            cancellation.clone(),
        ));
        handles.push(handle);
    }
    let result = async {
        for handle in &handles {
            if tokio::time::timeout(START_TIMEOUT, handle.listening()).await?.is_none() { return Err(std::io::Error::other("A listener failed before readiness").into()); }
        }
        // Honor a signal received during preflight at this safe cleanup boundary.
        tokio::select! { biased; signal = termination.wait() => return signal.map_err(Error::from), _ = std::future::ready(()) => {} }
        if let Some(worker)=services.mailer {tasks.spawn(worker.run(cancellation.clone()));}
        tasks.spawn(services.schedule.run(cancellation.clone()));
        tasks.spawn(services.domains.run(cancellation.clone()));
        if mode.admin() {
            // Independent slots: a slow receiver delays no delivery but its own.
            let slots = std::iter::repeat_n(false, WEBHOOK_SLOTS).chain([true]);
            for mailbox in slots {
                tasks.spawn(integrate(services.integrations.clone(), mailbox, cancellation.clone()));
            }
        }
        services.health.started();
        let readiness = serde_json::to_string(&addresses)?;
        eprintln!("RUPHISH_READY {readiness}");
        tracing::info!("listeners_ready");
        tokio::select! {
            signal = termination.wait() => signal.map_err(Error::from),
            exited = tasks.join_next() => Err(std::io::Error::other(format!("A required {mode:?} listener exited unexpectedly: {exited:?}")).into()),
        }
    }.await;
    services.health.draining();
    cancellation.cancel();
    tracing::info!("shutdown_started");
    // Cancellation asks each owned listener to drain, rather than dropping its serving future.
    let drained = tokio::time::timeout(DRAIN_TIMEOUT + Duration::from_secs(1), async {
        let mut failure = None;
        while let Some(task) = tasks.join_next().await {
            let result = task
                .map_err(Error::from)
                .and_then(|result| result.map_err(Error::from));
            if let Err(error) = result {
                failure.get_or_insert(error);
            }
        }
        failure.map_or(Ok(()), Err)
    })
    .await;
    match drained {
        Ok(outcome) => outcome?,
        Err(_) => {
            for handle in &handles {
                handle.shutdown();
            }
            tasks.abort_all();
            while tasks.join_next().await.is_some() {}
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "HTTP drain deadline exceeded",
            )
            .into());
        }
    }
    tracing::info!("listeners_and_workers_stopped");
    result
}

async fn serve(
    listener: TcpListener,
    tls: Option<RustlsConfig>,
    router: axum::Router,
    handle: Handle<SocketAddr>,
    cancellation: CancellationToken,
) -> Result<(), std::io::Error> {
    let owned_handle = handle.clone();
    let serving = async move {
        if let Some(tls) = tls {
            configured(axum_server::from_tcp_rustls(listener, tls)?)
                .handle(owned_handle)
                .serve(router.into_make_service_with_connect_info::<SocketAddr>())
                .await
        } else {
            configured(axum_server::from_tcp(listener)?)
                .handle(owned_handle)
                .serve(router.into_make_service_with_connect_info::<SocketAddr>())
                .await
        }
    };
    tokio::pin!(serving);
    tokio::select! {
        result = &mut serving => result,
        _ = cancellation.cancelled() => {
            handle.graceful_shutdown(Some(DRAIN_TIMEOUT));
            serving.await
        }
    }
}

fn configured<A>(
    mut server: axum_server::Server<SocketAddr, A>,
) -> axum_server::Server<SocketAddr, A> {
    server
        .http_builder()
        .http1()
        .timer(hyper_util::rt::TokioTimer::new())
        .header_read_timeout(Duration::from_secs(10));
    server
}

struct Termination {
    #[cfg(unix)]
    interrupt: tokio::signal::unix::Signal,
    #[cfg(unix)]
    terminate: tokio::signal::unix::Signal,
    #[cfg(windows)]
    interrupt: tokio::signal::windows::CtrlC,
    #[cfg(windows)]
    terminate: tokio::signal::windows::CtrlBreak,
}

impl Termination {
    fn new() -> Result<Self, std::io::Error> {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{SignalKind, signal};
            Ok(Self {
                interrupt: signal(SignalKind::interrupt())?,
                terminate: signal(SignalKind::terminate())?,
            })
        }
        #[cfg(windows)]
        {
            Ok(Self {
                interrupt: tokio::signal::windows::ctrl_c()?,
                terminate: tokio::signal::windows::ctrl_break()?,
            })
        }
    }
    async fn wait(&mut self) -> Result<(), std::io::Error> {
        tokio::select! { _ = self.interrupt.recv() => Ok(()), _ = self.terminate.recv() => Ok(()) }
    }
}

fn admin_assets() -> Result<ruphish_http::server::AdminAssets, std::io::Error> {
    #[cfg(feature = "embedded-assets")]
    {
        ruphish_http::server::embedded_admin_router()
    }
    #[cfg(not(feature = "embedded-assets"))]
    {
        ruphish_http::server::admin_router(Path::new("dist/admin"))
    }
}
