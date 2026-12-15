use std::{
    mem::size_of,
    net::{SocketAddr, TcpStream},
    os::windows::io::{AsRawSocket, FromRawSocket},
    ptr,
    time::Instant,
};

use windows_sys::Win32::Networking::WinSock::{
    AF_INET, AF_INET6, FD_SET, FIONBIO, IN_ADDR, IN_ADDR_0, IN6_ADDR, IN6_ADDR_0, INVALID_SOCKET,
    IPPROTO_TCP, SO_ERROR, SOCK_STREAM, SOCKADDR_IN, SOCKADDR_IN6, SOCKET_ERROR, SOL_SOCKET,
    TIMEVAL, WSA_FLAG_NO_HANDLE_INHERIT, WSACleanup, WSADATA, WSAEWOULDBLOCK, WSAGetLastError,
    WSASocketW, WSAStartup, connect, getsockopt, ioctlsocket, select,
};

use crate::sharing::TunnelFailure;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ProbeError {
    Connect,
    Setup,
}

pub(super) struct OriginProbe {
    stream: TcpStream,
    // Drop the socket before releasing its Winsock startup reference.
    _winsock: Winsock,
    deadline: Instant,
}

impl OriginProbe {
    pub(super) fn start(origin: SocketAddr, deadline: Instant) -> Result<Self, ProbeError> {
        if !matches!(origin, SocketAddr::V4(address) if address.ip().octets() == [127, 0, 0, 1] && address.port() != 0)
            && !matches!(origin, SocketAddr::V6(address) if address.ip().octets() == std::net::Ipv6Addr::LOCALHOST.octets() && address.scope_id() == 0 && address.port() != 0)
        {
            return Err(ProbeError::Setup);
        }
        if Instant::now() >= deadline {
            return Err(ProbeError::Setup);
        }
        let winsock = Winsock::start().map_err(|_| ProbeError::Setup)?;
        let family = match origin {
            SocketAddr::V4(_) => AF_INET,
            SocketAddr::V6(_) => AF_INET6,
        };
        // SAFETY: Winsock is initialized; null selects the default TCP provider for family.
        let socket = unsafe {
            WSASocketW(
                i32::from(family),
                SOCK_STREAM,
                IPPROTO_TCP,
                ptr::null(),
                0,
                WSA_FLAG_NO_HANDLE_INHERIT,
            )
        };
        if socket == INVALID_SOCKET {
            return Err(ProbeError::Setup);
        }
        // SAFETY: WSASocketW returned a uniquely owned, non-inheritable TCP socket.
        let stream = unsafe { TcpStream::from_raw_socket(socket as _) };
        let mut nonblocking = 1;
        // SAFETY: stream owns socket and nonblocking is a writable ULONG.
        if unsafe { ioctlsocket(socket, FIONBIO, &mut nonblocking) } == SOCKET_ERROR {
            return Err(ProbeError::Setup);
        }
        // SAFETY: socket is live and nonblocking; each address matches its socket family.
        let result = unsafe {
            match origin {
                SocketAddr::V4(origin) => {
                    let address = SOCKADDR_IN {
                        sin_family: AF_INET,
                        sin_port: origin.port().to_be(),
                        sin_addr: IN_ADDR {
                            S_un: IN_ADDR_0 {
                                S_addr: u32::from_ne_bytes(origin.ip().octets()),
                            },
                        },
                        sin_zero: [0; 8],
                    };
                    connect(
                        socket,
                        ptr::from_ref(&address).cast(),
                        size_of::<SOCKADDR_IN>() as i32,
                    )
                }
                SocketAddr::V6(origin) => {
                    let address = SOCKADDR_IN6 {
                        sin6_family: AF_INET6,
                        sin6_port: origin.port().to_be(),
                        sin6_addr: IN6_ADDR {
                            u: IN6_ADDR_0 {
                                Byte: origin.ip().octets(),
                            },
                        },
                        ..SOCKADDR_IN6::default()
                    };
                    connect(
                        socket,
                        ptr::from_ref(&address).cast(),
                        size_of::<SOCKADDR_IN6>() as i32,
                    )
                }
            }
        };
        // SAFETY: Read this thread's last Winsock error only after a failed connect.
        if result == SOCKET_ERROR {
            let error = unsafe { WSAGetLastError() };
            if error != WSAEWOULDBLOCK {
                return Err(ProbeError::Connect);
            }
        }
        Ok(Self {
            stream,
            _winsock: winsock,
            deadline,
        })
    }

    pub(super) fn connected(&self) -> Result<Option<&TcpStream>, ProbeError> {
        let socket = self.stream.as_raw_socket() as _;
        let mut writable = FD_SET {
            fd_count: 1,
            ..FD_SET::default()
        };
        writable.fd_array[0] = socket;
        let mut exceptional = writable;
        let timeout = TIMEVAL::default();
        // SAFETY: Both sets contain the same live socket, and the zero timeout polls.
        let ready = unsafe {
            select(
                0,
                ptr::null_mut(),
                &mut writable,
                &mut exceptional,
                &timeout,
            )
        };
        match ready {
            0 => {
                return if Instant::now() >= self.deadline {
                    Err(ProbeError::Connect)
                } else {
                    Ok(None)
                };
            }
            SOCKET_ERROR => return Err(ProbeError::Setup),
            _ => {}
        }

        // Winsock reports connect success in writefds and failure in exceptfds.
        // SO_ERROR retrieves and clears the per-socket error.
        let mut error = 0_i32;
        let mut length = size_of::<i32>() as i32;
        // SAFETY: The socket is live; the buffer and length match the SO_ERROR integer option.
        let status = unsafe {
            getsockopt(
                socket,
                SOL_SOCKET,
                SO_ERROR,
                ptr::from_mut(&mut error).cast(),
                &mut length,
            )
        };
        if status != 0 || error != 0 || exceptional.fd_count != 0 || writable.fd_count != 1 {
            return Err(if error != 0 {
                ProbeError::Connect
            } else {
                ProbeError::Setup
            });
        }
        Ok(Some(&self.stream))
    }
}

struct Winsock;

impl Winsock {
    fn start() -> Result<Self, TunnelFailure> {
        let mut data = WSADATA::default();
        // SAFETY: data is writable for the full WSADATA result; request Winsock 2.2.
        if unsafe { WSAStartup(0x0202, &mut data) } != 0 {
            return Err(TunnelFailure::StartupFailed);
        }
        let winsock = Self;
        if data.wVersion != 0x0202 {
            return Err(TunnelFailure::StartupFailed);
        }
        Ok(winsock)
    }
}

impl Drop for Winsock {
    fn drop(&mut self) {
        // SAFETY: Each guard balances one successful WSAStartup after its socket is closed.
        unsafe { WSACleanup() };
    }
}
