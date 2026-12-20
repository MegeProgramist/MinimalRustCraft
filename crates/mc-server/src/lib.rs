//! Runnable server core crate.

pub mod bedrock;
pub mod inventory;
pub mod java;
pub mod mobs;
pub mod shutdown;
pub mod state;
pub mod world;

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;

use mc_core::{Config, ConfigError, JavaConfig};
use socket2::{Domain, Protocol, Socket, Type};
use thiserror::Error;
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::watch;

pub use state::ServerState;

#[derive(Debug, Error)]
pub enum ServerError {
    #[error("invalid configuration: {0}")]
    Config(#[from] ConfigError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("listener task failed: {0}")]
    Task(#[from] tokio::task::JoinError),
}

type ListenerResult = Result<(), ServerError>;

/// Run both edition frontends until the shutdown flag is raised or a listener
/// fails. All sockets are bound before this function starts serving so a bind
/// failure is reported immediately and does not leave a half-started server.
pub async fn run(config: Config, mut shutdown: watch::Receiver<bool>) -> Result<(), ServerError> {
    let state = Arc::new(ServerState::new(config)?);

    let java_listener = bind_java(&state.config.server)?;
    let mut java_task = tokio::spawn(java::serve(
        java_listener,
        Arc::clone(&state),
        shutdown.clone(),
    ));

    let bedrock_task = if state.config.bedrock.enabled {
        let socket = UdpSocket::bind(state.config.bedrock.socket_addr()).await?;
        tokio::spawn(bedrock::serve(socket, Arc::clone(&state), shutdown.clone()))
    } else {
        tracing::info!("Bedrock listener disabled by configuration");
        let mut disabled_shutdown = shutdown.clone();
        tokio::spawn(async move {
            shutdown::wait_for_shutdown(&mut disabled_shutdown).await;
            Ok(())
        })
    };
    let mut bedrock_task = bedrock_task;
    let mut mob_task = tokio::spawn(mobs::serve(Arc::clone(&state), shutdown.clone()));

    tracing::info!(
        world = %state.config.world.name,
        seed = state.world.seed(),
        gamemode = %state.config.world.gamemode,
        view_distance = state.config.world.view_distance,
        "server core started"
    );

    let mut exit_reason: Option<Result<(), ServerError>> = None;
    let mut java_finished = false;
    let mut bedrock_finished = false;
    let mut mobs_finished = false;

    tokio::select! {
        _ = shutdown::wait_for_shutdown(&mut shutdown) => {
            tracing::info!("shutdown requested");
        }
        joined = &mut java_task => {
            java_finished = true;
            record_listener_exit("java", joined, &mut exit_reason);
        }
        joined = &mut bedrock_task => {
            bedrock_finished = true;
            record_listener_exit("bedrock", joined, &mut exit_reason);
        }
        joined = &mut mob_task => {
            mobs_finished = true;
            record_listener_exit("mobs", joined, &mut exit_reason);
        }
    }

    // Stop every listener promptly even when only one of them failed.
    // JoinHandles whose branch completed in `select!` must not be polled again.
    if !java_finished {
        if !java_task.is_finished() {
            java_task.abort();
        }
        let _ = java_task.await;
    }
    if !bedrock_finished {
        if !bedrock_task.is_finished() {
            bedrock_task.abort();
        }
        let _ = bedrock_task.await;
    }
    if !mobs_finished {
        if !mob_task.is_finished() {
            mob_task.abort();
        }
        let _ = mob_task.await;
    }

    match exit_reason {
        Some(result) => result,
        None => Ok(()),
    }
}

/// Bind the Java listener. A wildcard IPv4 bind (`0.0.0.0`, the default) is
/// promoted to a dual-stack IPv6 socket (`[::]` with `IPV6_V6ONLY=0`) so that
/// clients resolving `localhost` to `::1` can connect too. If IPv6 is
/// unavailable we transparently fall back to the IPv4 wildcard.
fn bind_java(cfg: &JavaConfig) -> io::Result<TcpListener> {
    if cfg.bind == IpAddr::V4(Ipv4Addr::UNSPECIFIED) {
        match bind_dual_stack(cfg.port) {
            Ok(listener) => {
                tracing::debug!("Java listener bound as dual-stack IPv4+IPv6");
                return Ok(listener);
            }
            Err(error) => {
                tracing::warn!(
                    %error,
                    "dual-stack bind failed, falling back to IPv4-only listener"
                );
            }
        }
    }
    // bind() needs an async context only for DNS; this is a numeric IP.
    let std_listener = std::net::TcpListener::bind(cfg.socket_addr())?;
    std_listener.set_nonblocking(true)?;
    TcpListener::from_std(std_listener)
}

fn bind_dual_stack(port: u16) -> io::Result<TcpListener> {
    let socket = Socket::new(Domain::IPV6, Type::STREAM, Some(Protocol::TCP))?;
    socket.set_only_v6(false)?;
    socket.set_reuse_address(true)?;
    socket.set_nonblocking(true)?;
    socket.bind(&SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), port).into())?;
    socket.listen(1024)?;
    let std_listener: std::net::TcpListener = socket.into();
    TcpListener::from_std(std_listener)
}

fn record_listener_exit(
    name: &'static str,
    joined: Result<ListenerResult, tokio::task::JoinError>,
    exit_reason: &mut Option<Result<(), ServerError>>,
) {
    match joined {
        Ok(Ok(())) => {
            tracing::debug!(listener = name, "listener stopped");
        }
        Ok(Err(error)) => {
            tracing::error!(listener = name, %error, "listener failed");
            *exit_reason = Some(Err(error));
        }
        Err(error) => {
            tracing::error!(listener = name, %error, "listener task failed");
            *exit_reason = Some(Err(ServerError::Task(error)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn wildcard_java_bind_accepts_ipv4_and_ipv6() {
        let cfg = JavaConfig {
            bind: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            port: 0,
            ..JavaConfig::default()
        };
        let listener = bind_java(&cfg).expect("bind wildcard listener");
        let port = listener.local_addr().unwrap().port();

        let accept_task = tokio::spawn(async move {
            let (_first, _) = listener.accept().await.unwrap();
            let (_second, _) = listener.accept().await.unwrap();
        });

        let _v4 =
            tokio::net::TcpStream::connect(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port))
                .await
                .expect("connect over IPv4");
        let _v6 =
            tokio::net::TcpStream::connect(SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), port))
                .await
                .expect("connect over IPv6");

        tokio::time::timeout(std::time::Duration::from_secs(2), accept_task)
            .await
            .expect("accept both connections")
            .unwrap();
    }
}
