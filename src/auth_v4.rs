//! OSS V4 signing. Canonical query ordering is based on encoded keys.
use std::collections::HashMap;

use hmac::{Hmac, KeyInit, Mac};
use reqwest::header::HeaderMap;
use sha2::{Digest, Sha256};

use crate::{errors::Error, oss::encode_object_path};

pub(crate) const ALGORITHM: &str = "OSS4-HMAC-SHA256";
pub(crate) const PAYLOAD: &str = "UNSIGNED-PAYLOAD";

pub(crate) fn query<S: AsRef<str>>(params: &HashMap<S, Option<S>>) -> String {
    let mut pairs: Vec<_> = params
        .iter()
        .map(|(k, v)| {
            (
                urlencoding::encode(k.as_ref()).into_owned(),
                v.as_ref()
                    .map(|v| urlencoding::encode(v.as_ref()).into_owned()),
            )
        })
        .collect();
    pairs.sort_by(|a, b| a.0.cmp(&b.0));
    pairs
        .into_iter()
        .map(|(k, v)| match v {
            Some(v) if !v.is_empty() => format!("{k}={v}"),
            _ => k,
        })
        .collect::<Vec<_>>()
        .join("&")
}

pub(crate) fn canonical_request(
    method: &str,
    bucket: &str,
    object: &str,
    query: &str,
    headers: &HeaderMap,
) -> Result<String, Error> {
    let path = if bucket.is_empty() {
        "/".to_owned()
    } else {
        format!("/{bucket}/{object}")
    };
    let mut names: Vec<_> = headers
        .keys()
        .filter(|k| {
            k.as_str().starts_with("x-oss-") || matches!(k.as_str(), "content-type" | "content-md5")
        })
        .collect();
    names.sort_by_key(|k| k.as_str());
    let mut canonical_headers = String::new();
    for name in names {
        let values = headers
            .get_all(name)
            .iter()
            .map(|v| {
                v.to_str()
                    .map(str::trim)
                    .map_err(|_| Error::Signing("signed headers must contain ASCII text".into()))
            })
            .collect::<Result<Vec<_>, _>>()?;
        canonical_headers.push_str(&format!("{}:{}\n", name.as_str(), values.join(",")));
    }
    Ok(format!(
        "{method}\n{}\n{query}\n{canonical_headers}\n\n{PAYLOAD}",
        encode_object_path(&path)
    ))
}

pub(crate) fn scope(timestamp: &str, region: &str) -> String {
    format!("{}/{region}/oss/aliyun_v4_request", &timestamp[..8])
}

pub(crate) fn signature(secret: &str, region: &str, timestamp: &str, canonical: &str) -> String {
    let mut key = format!("aliyun_v4{secret}").into_bytes();
    for part in [&timestamp[..8], region, "oss", "aliyun_v4_request"] {
        key = mac(&key, part.as_bytes());
    }
    let hash = hex(&Sha256::digest(canonical.as_bytes()));
    let to_sign = format!(
        "{ALGORITHM}\n{timestamp}\n{}\n{hash}",
        scope(timestamp, region)
    );
    hex(&mac(&key, to_sign.as_bytes()))
}

fn mac(key: &[u8], value: &[u8]) -> Vec<u8> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts keys of any size");
    mac.update(value);
    mac.finalize().into_bytes().to_vec()
}

fn hex(value: &[u8]) -> String {
    use std::fmt::Write;
    let mut result = String::with_capacity(value.len() * 2);
    for byte in value {
        write!(result, "{byte:02x}").expect("writing to String cannot fail");
    }
    result
}
