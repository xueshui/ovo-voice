use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use rand::RngCore;

pub const MAGIC: u32 = 0x2112_A442;
pub const BINDING_REQUEST: u16 = 0x0001;
pub const BINDING_SUCCESS: u16 = 0x0101;
pub const BINDING_ERROR: u16 = 0x0111;
pub const ALLOCATE_REQUEST: u16 = 0x0003;
pub const ALLOCATE_SUCCESS: u16 = 0x0103;
pub const REFRESH_REQUEST: u16 = 0x0004;
pub const REFRESH_SUCCESS: u16 = 0x0104;
pub const CREATE_PERMISSION_REQUEST: u16 = 0x0008;
pub const CREATE_PERMISSION_SUCCESS: u16 = 0x0008 + 0x0100;
pub const SEND_INDICATION: u16 = 0x0016;
pub const DATA_INDICATION: u16 = 0x0017;

pub const ATTR_MAPPED: u16 = 0x0001;
pub const ATTR_USERNAME: u16 = 0x0006;
pub const ATTR_MESSAGE_INTEGRITY: u16 = 0x0008;
pub const ATTR_ERROR_CODE: u16 = 0x0009;
pub const ATTR_LIFETIME: u16 = 0x000D;
pub const ATTR_XOR_PEER: u16 = 0x0012;
pub const ATTR_DATA: u16 = 0x0013;
pub const ATTR_REALM: u16 = 0x0014;
pub const ATTR_NONCE: u16 = 0x0015;
pub const ATTR_XOR_RELAYED: u16 = 0x0016;
pub const ATTR_REQUESTED_TRANSPORT: u16 = 0x0019;
pub const ATTR_XOR_MAPPED: u16 = 0x0020;

#[derive(Debug, Clone)]
pub struct StunMessage {
    pub typ: u16,
    pub tid: [u8; 12],
    pub attrs: Vec<(u16, Vec<u8>)>,
}

impl StunMessage {
    pub fn new(typ: u16) -> Self {
        let mut tid = [0u8; 12];
        rand::thread_rng().fill_bytes(&mut tid);
        Self {
            typ,
            tid,
            attrs: Vec::new(),
        }
    }

    pub fn with(mut self, kind: u16, value: Vec<u8>) -> Self {
        self.attrs.push((kind, value));
        self
    }

    pub fn set(&mut self, kind: u16, value: Vec<u8>) {
        self.attrs.retain(|(t, _)| *t != kind);
        self.attrs.push((kind, value));
    }

    pub fn get(&self, kind: u16) -> Option<&[u8]> {
        self.attrs
            .iter()
            .find(|(t, _)| *t == kind)
            .map(|(_, v)| v.as_slice())
    }

    pub fn is_success(&self) -> bool {
        (self.typ & 0x0110) == 0x0100
    }

    pub fn is_error(&self) -> bool {
        (self.typ & 0x0110) == 0x0110
    }

    pub fn error_code(&self) -> u16 {
        match self.get(ATTR_ERROR_CODE) {
            Some(value) if value.len() >= 4 => {
                ((value[2] & 0x07) as u16) * 100 + (value[3] & 0x7F) as u16
            }
            _ => 0,
        }
    }

    pub fn encode(&self, key: Option<&[u8]>) -> Vec<u8> {
        let mut attr_len = 0usize;
        for (_, value) in &self.attrs {
            attr_len += 4 + ((value.len() + 3) & !3);
        }
        let total = 20 + attr_len + if key.is_some() { 24 } else { 0 };
        let mut out = vec![0u8; total];
        write_u16(&mut out, 0, self.typ);
        write_u16(&mut out, 2, (attr_len + if key.is_some() { 24 } else { 0 }) as u16);
        write_u32(&mut out, 4, MAGIC);
        out[8..20].copy_from_slice(&self.tid);
        let mut offset = 20;
        for (kind, value) in &self.attrs {
            write_u16(&mut out, offset, *kind);
            write_u16(&mut out, offset + 2, value.len() as u16);
            out[offset + 4..offset + 4 + value.len()].copy_from_slice(value);
            offset += 4 + ((value.len() + 3) & !3);
        }
        if let Some(key) = key {
            use hmac::{Hmac, Mac};
            use sha1::Sha1;
            let mut mac = Hmac::<Sha1>::new_from_slice(key).expect("hmac");
            mac.update(&out[..offset]);
            let digest = mac.finalize().into_bytes();
            write_u16(&mut out, offset, ATTR_MESSAGE_INTEGRITY);
            write_u16(&mut out, offset + 2, 20);
            out[offset + 4..offset + 24].copy_from_slice(&digest[..20]);
        }
        out
    }

    pub fn parse(data: &[u8]) -> Option<Self> {
        if data.len() < 20 || data[0] & 0xC0 != 0 {
            return None;
        }
        if read_u32(data, 4) != MAGIC {
            return None;
        }
        let length = read_u16(data, 2) as usize;
        if 20 + length > data.len() {
            return None;
        }
        let mut tid = [0u8; 12];
        tid.copy_from_slice(&data[8..20]);
        let mut attrs = Vec::new();
        let mut offset = 20;
        let end = 20 + length;
        while offset + 4 <= end {
            let kind = read_u16(data, offset);
            let len = read_u16(data, offset + 2) as usize;
            if offset + 4 + len > end {
                break;
            }
            attrs.push((kind, data[offset + 4..offset + 4 + len].to_vec()));
            offset += 4 + ((len + 3) & !3);
        }
        Some(Self { typ: read_u16(data, 0), tid, attrs })
    }
}

pub fn looks_like_stun(data: &[u8]) -> bool {
    data.len() >= 20 && data[0] & 0xC0 == 0 && read_u32(data, 4) == MAGIC
}

pub fn binding_request() -> StunMessage {
    StunMessage::new(BINDING_REQUEST)
}

pub fn encode_xor_address(addr: &SocketAddr, tid: &[u8; 12]) -> Vec<u8> {
    let is_v6 = addr.is_ipv6();
    let mut value = vec![0u8; if is_v6 { 20 } else { 8 }];
    value[1] = if is_v6 { 0x02 } else { 0x01 };
    let port = addr.port() ^ ((MAGIC >> 16) as u16);
    value[2..4].copy_from_slice(&port.to_be_bytes());
    match addr.ip() {
        IpAddr::V4(ip) => {
            let octets = ip.octets();
            let mask = MAGIC.to_be_bytes();
            for i in 0..4 {
                value[4 + i] = octets[i] ^ mask[i];
            }
        }
        IpAddr::V6(ip) => {
            let octets = ip.octets();
            let mut mask = [0u8; 16];
            mask[..4].copy_from_slice(&MAGIC.to_be_bytes());
            mask[4..].copy_from_slice(tid);
            for i in 0..16 {
                value[4 + i] = octets[i] ^ mask[i];
            }
        }
    }
    value
}

pub fn decode_xor_address(value: &[u8], tid: &[u8; 12]) -> Option<SocketAddr> {
    if value.len() < 8 {
        return None;
    }
    let is_v6 = value[1] == 0x02;
    let port = u16::from_be_bytes([value[2], value[3]]) ^ ((MAGIC >> 16) as u16);
    if is_v6 {
        if value.len() < 20 {
            return None;
        }
        let mut mask = [0u8; 16];
        mask[..4].copy_from_slice(&MAGIC.to_be_bytes());
        mask[4..].copy_from_slice(tid);
        let mut octets = [0u8; 16];
        for i in 0..16 {
            octets[i] = value[4 + i] ^ mask[i];
        }
        Some(SocketAddr::new(IpAddr::V6(Ipv6Addr::from(octets)), port))
    } else {
        let mask = MAGIC.to_be_bytes();
        let octets = [
            value[4] ^ mask[0],
            value[5] ^ mask[1],
            value[6] ^ mask[2],
            value[7] ^ mask[3],
        ];
        Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::from(octets)), port))
    }
}

pub fn is_private_ip(addr: &SocketAddr) -> bool {
    match addr.ip() {
        IpAddr::V4(ip) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        IpAddr::V6(ip) => ip.is_loopback() || (ip.segments()[0] & 0xFE00) == 0xFC00,
    }
}

pub fn write_u16(data: &mut [u8], offset: usize, value: u16) {
    data[offset..offset + 2].copy_from_slice(&value.to_be_bytes());
}

pub fn write_u32(data: &mut [u8], offset: usize, value: u32) {
    data[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
}

pub fn read_u16(data: &[u8], offset: usize) -> u16 {
    u16::from_be_bytes([data[offset], data[offset + 1]])
}

pub fn read_u32(data: &[u8], offset: usize) -> u32 {
    u32::from_be_bytes([data[offset], data[offset + 1], data[offset + 2], data[offset + 3]])
}
