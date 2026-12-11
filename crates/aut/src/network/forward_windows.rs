use std::ffi::CStr;
use std::io::{self, Read, Write};
use std::mem::{MaybeUninit, size_of};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream, ToSocketAddrs, UdpSocket};
use std::os::windows::io::AsRawSocket;
use std::ptr;
use std::time::{Duration, Instant};

use socket2::{Domain, Protocol, Socket, Type};
use windows_sys::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_NO_DATA, NO_ERROR};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
    GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses, GetBestInterfaceEx, IP_ADAPTER_ADDRESSES_LH,
};
use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows_sys::Win32::Networking::WinSock::{
    AF_INET, IN_ADDR, IN_ADDR_0, IP_UNICAST_IF, IPPROTO_IP, SOCKADDR_IN, SOCKET_ADDRESS,
    SOCKET_ERROR, WSAGetLastError, setsockopt,
};

use super::{Adapter, Msg, ProbeResult, UsbLink};

const HTTP_HOST: &str = "www.msftconnecttest.com";
const DNS_SERVERS: [Ipv4Addr; 2] = [Ipv4Addr::new(1, 1, 1, 1), Ipv4Addr::new(223, 5, 5, 5)];
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

pub(super) fn adapters() -> io::Result<Vec<Adapter>> {
    let flags = GAA_FLAG_INCLUDE_GATEWAYS
        | GAA_FLAG_SKIP_ANYCAST
        | GAA_FLAG_SKIP_DNS_SERVER
        | GAA_FLAG_SKIP_MULTICAST;
    let mut bytes = 15 * 1024;
    // An adapter can appear while the buffer is being sized. Retry the
    // enumeration with the size Windows reports when that happens.
    for _ in 0..3 {
        let mut buffer = Vec::<MaybeUninit<IP_ADAPTER_ADDRESSES_LH>>::with_capacity(
            (bytes as usize).div_ceil(size_of::<IP_ADAPTER_ADDRESSES_LH>()),
        );
        let mut entry = buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        // The allocation has suitable alignment and at least `bytes` writable
        // bytes. Windows initializes the linked list and owns its layout.
        let status = unsafe {
            GetAdaptersAddresses(u32::from(AF_INET), flags, ptr::null(), entry, &mut bytes)
        };
        match status {
            ERROR_NO_DATA => return Ok(Vec::new()),
            ERROR_BUFFER_OVERFLOW => continue,
            NO_ERROR => {}
            error => return Err(io::Error::from_raw_os_error(error as i32)),
        }
        let mut adapters = Vec::new();
        // Windows returned a linked list of initialized records. All pointers
        // below are used while its backing allocation is live.
        while let Some(record) = unsafe { entry.as_ref() } {
            if let Some(adapter) = unsafe { read_usb_adapter(record) } {
                adapters.push(adapter);
            }
            entry = record.Next;
        }
        return Ok(adapters);
    }
    Err(io::Error::other(
        "network adapter list changed during inspection",
    ))
}

// Safety: the adapter record and its pointers must come from a successful
// GetAdaptersAddresses call and the output buffer must still be alive.
unsafe fn read_usb_adapter(record: &IP_ADAPTER_ADDRESSES_LH) -> Option<Adapter> {
    if record.AdapterName.is_null() || record.Description.is_null() {
        return None;
    }
    let mut length = 0;
    while unsafe { *record.Description.add(length) } != 0 {
        length += 1;
    }
    let description =
        String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(record.Description, length) });
    if !tethering_description(&description) {
        return None;
    }
    let mut address = None;
    let mut unicast = record.FirstUnicastAddress;
    while let Some(item) = unsafe { unicast.as_ref() } {
        address = unsafe { read_ipv4(&item.Address) }
            .filter(|ip| !ip.is_unspecified() && !ip.is_link_local() && !ip.is_loopback());
        if address.is_some() {
            break;
        }
        unicast = item.Next;
    }

    let mut gateway = None;
    let mut next_gateway = record.FirstGatewayAddress;
    while let Some(item) = unsafe { next_gateway.as_ref() } {
        gateway = unsafe { read_ipv4(&item.Address) }.filter(|ip| !ip.is_unspecified());
        if gateway.is_some() {
            break;
        }
        next_gateway = item.Next;
    }
    Some(Adapter {
        id: unsafe { CStr::from_ptr(record.AdapterName.cast()) }
            .to_string_lossy()
            .into_owned(),
        index: unsafe { record.Anonymous1.Anonymous.IfIndex },
        up: record.OperStatus == IfOperStatusUp,
        address,
        gateway,
    })
}

fn tethering_description(description: &str) -> bool {
    let description = description.to_ascii_lowercase();
    description.contains("rndis")
        || description.contains("remote ndis")
        || (description.contains("ncm") && description.contains("usb"))
}

// Safety: SOCKET_ADDRESS comes from a live GetAdaptersAddresses record.
unsafe fn read_ipv4(address: &SOCKET_ADDRESS) -> Option<Ipv4Addr> {
    if address.iSockaddrLength < size_of::<SOCKADDR_IN>() as i32 {
        return None;
    }
    let socket = unsafe { address.lpSockaddr.cast::<SOCKADDR_IN>().as_ref()? };
    if socket.sin_family != AF_INET {
        return None;
    }
    Some(Ipv4Addr::from(
        unsafe { socket.sin_addr.S_un.S_addr }.to_ne_bytes(),
    ))
}

pub(super) fn system_interface(destination: Ipv4Addr) -> io::Result<u32> {
    let address = SOCKADDR_IN {
        sin_family: AF_INET,
        sin_addr: IN_ADDR {
            S_un: IN_ADDR_0 {
                S_addr: u32::from_ne_bytes(destination.octets()),
            },
        },
        ..Default::default()
    };
    let mut index = 0;
    // SOCKADDR_IN is a WinSock address with the AF_INET family. The output
    // points to a valid DWORD for the duration of the call.
    let status = unsafe { GetBestInterfaceEx(ptr::from_ref(&address).cast(), &mut index) };
    if status != NO_ERROR {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    Ok(index)
}

pub(super) fn probe(link: UsbLink) -> io::Result<ProbeResult> {
    let http_error = match test_http(link) {
        Ok(destination) => {
            return Ok(ProbeResult {
                destination,
                method: Msg::ProbeHttp,
            });
        }
        Err(error) => error,
    };

    let mut dns_error = None;
    for destination in DNS_SERVERS {
        match test_dns(link, destination) {
            Ok(()) => {
                return Ok(ProbeResult {
                    destination,
                    method: Msg::ProbePublicDns,
                });
            }
            Err(error) => dns_error = Some(error),
        }
    }
    let dns_error = dns_error.expect("at least one DNS server configured");
    Err(io::Error::other(format!(
        "HTTP: {http_error}. Public DNS: {dns_error}"
    )))
}

fn test_http(link: UsbLink) -> io::Result<Ipv4Addr> {
    let mut addresses = (HTTP_HOST, 80)
        .to_socket_addrs()?
        .filter_map(|address| match address {
            SocketAddr::V4(address) => Some(address),
            SocketAddr::V6(_) => None,
        });
    let target = addresses
        .next()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "probe host has no IPv4 address"))?;
    let socket = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
    set_outbound_interface(&socket, link.index)?;
    socket.bind(&SocketAddrV4::new(link.address, 0).into())?;
    socket.connect_timeout(&target.into(), PROBE_TIMEOUT)?;
    let mut stream: TcpStream = socket.into();
    stream.set_write_timeout(Some(PROBE_TIMEOUT))?;
    stream.write_all(
        b"GET /connecttest.txt HTTP/1.0\r\nHost: www.msftconnecttest.com\r\nConnection: close\r\n\r\n",
    )?;
    let start = Instant::now();
    let mut response = Vec::new();
    let mut chunk = [0; 1024];
    while response.len() < 4096 {
        let remaining = PROBE_TIMEOUT.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            break;
        }
        stream.set_read_timeout(Some(remaining))?;
        let length = stream.read(&mut chunk)?;
        if length == 0 {
            break;
        }
        response.extend_from_slice(&chunk[..length]);
        if is_connect_test(&response) {
            return Ok(*target.ip());
        }
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "unexpected HTTP probe response",
    ))
}

fn is_connect_test(response: &[u8]) -> bool {
    let Ok(response) = std::str::from_utf8(response) else {
        return false;
    };
    response
        .split_once("\r\n\r\n")
        .is_some_and(|(headers, body)| {
            let status = headers
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().nth(1));
            status == Some("200") && body.trim() == "Microsoft Connect Test"
        })
}

fn set_outbound_interface(socket: &impl AsRawSocket, index: u32) -> io::Result<()> {
    if index == 0 {
        return Err(io::Error::other(
            "Windows USB adapter has no IPv4 interface index",
        ));
    }
    let index = index.to_be_bytes();
    // In addition to binding the source address, constrain the outgoing route
    // to the USB interface. This is significant on a multihomed Windows host.
    let status = unsafe {
        setsockopt(
            socket.as_raw_socket() as usize,
            IPPROTO_IP,
            IP_UNICAST_IF,
            index.as_ptr(),
            index.len() as i32,
        )
    };
    if status == SOCKET_ERROR {
        return Err(io::Error::from_raw_os_error(unsafe { WSAGetLastError() }));
    }
    Ok(())
}

fn test_dns(link: UsbLink, destination: Ipv4Addr) -> io::Result<()> {
    let socket = UdpSocket::bind(SocketAddrV4::new(link.address, 0))?;
    socket.set_read_timeout(Some(PROBE_TIMEOUT))?;
    socket.set_write_timeout(Some(PROBE_TIMEOUT))?;
    set_outbound_interface(&socket, link.index)?;
    socket.connect(SocketAddrV4::new(destination, 53))?;
    // One DNS A query for example.com. The connected socket only accepts
    // responses from the probe endpoint.
    let query: [u8; 29] = [
        0x55, 0x53, 0x01, 0, 0, 1, 0, 0, 0, 0, 0, 0, 7, b'e', b'x', b'a', b'm', b'p', b'l', b'e',
        3, b'c', b'o', b'm', 0, 0, 1, 0, 1,
    ];
    socket.send(&query)?;
    let mut answer = [0; 512];
    let length = socket.recv(&mut answer)?;
    if length >= query.len()
        && answer[..2] == query[..2]
        && answer[2] & 0x82 == 0x80
        && answer[3] & 0x0f == 0
        && (answer[6] != 0 || answer[7] != 0)
        && answer[12..query.len()] == query[12..]
    {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "probe returned no valid DNS answer",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_tether_drivers() {
        assert!(tethering_description("Remote NDIS Compatible Device"));
        assert!(tethering_description("USB NCM Host Device"));
        assert!(!tethering_description("USB 10/100/1000 LAN"));
    }

    #[test]
    fn can_query_the_local_windows_adapter_list() {
        adapters().unwrap();
    }

    #[test]
    fn recognizes_the_expected_connectivity_response_only() {
        assert!(is_connect_test(
            b"HTTP/1.1 200 OK\r\nContent-Length: 22\r\n\r\nMicrosoft Connect Test"
        ));
        assert!(!is_connect_test(
            b"HTTP/1.1 302 Found\r\nLocation: /login\r\n\r\n"
        ));
        assert!(!is_connect_test(b"HTTP/1.1 200 OK\r\n\r\nNetwork login"));
    }
}
