//! Opens a voice WebSocket on the first address that answers.
//!
//! `tokio_tungstenite::connect_async` hands the host name to
//! `TcpStream::connect`, which tries the resolved addresses one after another
//! and waits for the system's own connect limit on each. A network that
//! advertises IPv6 but drops its packets lists those addresses first, so a
//! call never reached the working IPv4 address before the handshake limit.
use futures_util::stream::{FuturesUnordered, StreamExt};
use std::{future::Future, io, net::SocketAddr, time::Duration};
use tokio::net::TcpStream;
use tokio_tungstenite::{
    tungstenite::{
        error::UrlError,
        handshake::client::{Request, Response},
        Error,
    },
    MaybeTlsStream, WebSocketStream,
};

/// How long one address may stay silent before the next is tried alongside
/// it. RFC 8305 recommends 250 ms.
const HEAD_START: Duration = Duration::from_millis(250);

pub(crate) type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub(crate) async fn open(request: Request) -> Result<(Socket, Response), Error> {
    let uri = request.uri();
    let host = uri.host().ok_or(Error::Url(UrlError::NoHostName))?;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let port = uri
        .port_u16()
        .or(match uri.scheme_str() {
            Some("wss") => Some(443),
            Some("ws") => Some(80),
            _ => None,
        })
        .ok_or(Error::Url(UrlError::UnsupportedUrlScheme))?;
    let found = tokio::net::lookup_host((host, port)).await?.collect();
    let stream = first_to_answer(alternate(found), TcpStream::connect).await?;
    stream.set_nodelay(true)?;
    tokio_tungstenite::client_async_tls_with_config(request, stream, None, None).await
}

/// The resolver's preferred family stays first. The other family follows
/// each of its addresses, so one dead family costs a single head start.
fn alternate(found: Vec<SocketAddr>) -> Vec<SocketAddr> {
    let first_is_v6 = found.first().is_some_and(SocketAddr::is_ipv6);
    let (mut lead, mut other): (Vec<_>, Vec<_>) = found
        .into_iter()
        .partition(|addr| addr.is_ipv6() == first_is_v6);
    lead.reverse();
    other.reverse();
    let mut order = Vec::with_capacity(lead.len() + other.len());
    while !lead.is_empty() || !other.is_empty() {
        order.extend(lead.pop());
        order.extend(other.pop());
    }
    order
}

/// Tries the addresses in order and returns the first connection. An address
/// that fails gives way to the next at once. One that stays silent keeps
/// trying while the next starts after `HEAD_START`.
async fn first_to_answer<S, F, Fut>(addrs: Vec<SocketAddr>, connect: F) -> io::Result<S>
where
    F: Fn(SocketAddr) -> Fut,
    Fut: Future<Output = io::Result<S>>,
{
    let mut last = io::Error::new(io::ErrorKind::AddrNotAvailable, "No address to connect to");
    let mut waiting = addrs.into_iter();
    let mut dialling = FuturesUnordered::new();
    loop {
        if dialling.is_empty() {
            match waiting.next() {
                Some(addr) => dialling.push(connect(addr)),
                None => return Err(last),
            }
        }
        tokio::select! {
            Some(answer) = dialling.next() => match answer {
                Ok(stream) => return Ok(stream),
                Err(error) => {
                    last = error;
                    dialling.extend(waiting.next().map(&connect));
                }
            },
            _ = tokio::time::sleep(HEAD_START), if waiting.len() > 0 => {
                dialling.extend(waiting.next().map(&connect));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    use tokio::time::{sleep, timeout};

    fn addr(text: &str) -> SocketAddr {
        text.parse().unwrap()
    }

    #[tokio::test]
    async fn a_silent_first_address_does_not_hold_up_the_next_one() {
        // IPv6 is advertised but its packets are dropped: the first address
        // never answers and never fails.
        let dead = addr("[2001:db8::1]:443");
        let alive = addr("192.0.2.7:443");
        let started = Instant::now();
        let winner = timeout(
            Duration::from_secs(3),
            first_to_answer(vec![dead, alive], |to| async move {
                if to == dead {
                    std::future::pending::<()>().await;
                }
                sleep(Duration::from_millis(20)).await;
                Ok(to)
            }),
        )
        .await
        .expect("the working address was never tried")
        .unwrap();
        assert_eq!(winner, alive);
        assert!(started.elapsed() >= HEAD_START);
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[tokio::test]
    async fn cancelling_a_call_drops_the_pending_connection() {
        let (started, mut attempts) = tokio::sync::mpsc::unbounded_channel();
        let first = addr("192.0.2.1:443");
        let second = addr("[2001:db8::1]:443");
        let mut call = Box::pin(first_to_answer(vec![first, second], move |to| {
            let started = started.clone();
            async move {
                started.send(to).unwrap();
                std::future::pending::<io::Result<()>>().await
            }
        }));
        assert!(futures_util::poll!(&mut call).is_pending());
        assert_eq!(attempts.try_recv().unwrap(), first);
        drop(call);
        assert_eq!(
            attempts.try_recv(),
            Err(tokio::sync::mpsc::error::TryRecvError::Disconnected)
        );
    }

    #[tokio::test]
    async fn a_refused_address_gives_way_at_once_and_a_healthy_one_is_not_raced() {
        let refused = addr("[2001:db8::1]:443");
        let alive = addr("192.0.2.7:443");
        let started = Instant::now();
        let winner = first_to_answer(vec![refused, alive], |to| async move {
            if to == refused {
                return Err(io::Error::from(io::ErrorKind::ConnectionRefused));
            }
            Ok(to)
        })
        .await
        .unwrap();
        assert_eq!(winner, alive);
        assert!(started.elapsed() < HEAD_START);

        // A first address that answers within the head start is the only
        // one that is dialled.
        let tried = std::sync::Mutex::new(vec![]);
        let winner = first_to_answer(vec![alive, refused], |to| {
            tried.lock().unwrap().push(to);
            async move {
                sleep(Duration::from_millis(30)).await;
                Ok(to)
            }
        })
        .await
        .unwrap();
        assert_eq!(winner, alive);
        assert_eq!(*tried.lock().unwrap(), [alive]);
    }

    #[tokio::test]
    async fn when_no_address_answers_the_last_failure_is_reported() {
        let error = first_to_answer(
            vec![addr("192.0.2.7:443"), addr("192.0.2.8:443")],
            |to| async move {
                Err::<(), _>(io::Error::new(
                    io::ErrorKind::ConnectionRefused,
                    to.to_string(),
                ))
            },
        )
        .await
        .unwrap_err();
        assert_eq!(error.to_string(), "192.0.2.8:443");
        let none = first_to_answer(vec![], |to| async move { Ok(to) }).await;
        assert_eq!(none.unwrap_err().kind(), io::ErrorKind::AddrNotAvailable);
    }

    #[test]
    fn families_alternate_and_the_resolver_choice_leads() {
        let order = alternate(vec![
            addr("[2001:db8::1]:443"),
            addr("[2001:db8::2]:443"),
            addr("[2001:db8::3]:443"),
            addr("192.0.2.1:443"),
            addr("192.0.2.2:443"),
        ]);
        assert_eq!(
            order,
            [
                addr("[2001:db8::1]:443"),
                addr("192.0.2.1:443"),
                addr("[2001:db8::2]:443"),
                addr("192.0.2.2:443"),
                addr("[2001:db8::3]:443"),
            ]
        );
        let only = alternate(vec![addr("192.0.2.1:443"), addr("192.0.2.2:443")]);
        assert_eq!(only, [addr("192.0.2.1:443"), addr("192.0.2.2:443")]);
    }

    #[tokio::test]
    async fn a_socket_opens_through_a_host_name_with_a_dead_first_address() {
        // `localhost` resolves to ::1 and 127.0.0.1. Only IPv4 listens here.
        use futures_util::SinkExt;
        use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = server.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (stream, _) = server.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            ws.send(Message::Text("ready".into())).await.unwrap();
        });
        let request = format!("ws://localhost:{port}/call")
            .into_client_request()
            .unwrap();
        let (mut ws, _) = timeout(Duration::from_secs(5), open(request))
            .await
            .unwrap()
            .unwrap();
        let first = ws.next().await.unwrap().unwrap();
        assert_eq!(first, Message::Text("ready".into()));
    }
}
