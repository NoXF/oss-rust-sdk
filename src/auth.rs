use reqwest::header::{CONTENT_TYPE, DATE};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use hmac::{Hmac, KeyInit, Mac};

type HmacSha1 = Hmac<sha1::Sha1>;

use super::oss::OSS;

#[allow(clippy::too_many_arguments)]
pub trait Auth {
    fn sign(
        &self,
        verb: &str,
        key_secret: &str,
        bucket: &str,
        object: &str,
        oss_resources: &str,
        headers: &HeaderMap,
    ) -> String;

    fn oss_sign(
        &self,
        verb: &str,
        key_id: &str,
        key_secret: &str,
        bucket: &str,
        object: &str,
        oss_resources: &str,
        headers: &HeaderMap,
    ) -> String;
}

impl<'a> Auth for OSS<'a> {
    fn sign(
        &self,
        verb: &str,
        key_secret: &str,
        bucket: &str,
        object: &str,
        oss_resources: &str,
        headers: &HeaderMap,
    ) -> String {
        let date = headers
            .get("x-oss-date")
            .or_else(|| headers.get(DATE))
            .map(|d| d.to_str().unwrap_or_default())
            .unwrap_or_default();
        let content_type = headers
            .get(CONTENT_TYPE)
            .map(|c| c.to_str().unwrap_or_default())
            .unwrap_or_default();
        let content_md5 = headers
            .get("Content-MD5")
            .map(|md5| md5.to_str().unwrap_or_default())
            .unwrap_or_default();

        let mut oss_headers: Vec<(&HeaderName, &HeaderValue)> = headers
            .iter()
            .filter(|(k, _)| k.as_str().starts_with("x-oss-"))
            .collect();
        oss_headers.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
        let mut oss_headers_str = String::new();
        for (k, v) in oss_headers {
            oss_headers_str += &format!(
                "{}:{}\n",
                k.to_owned().as_str(),
                v.to_str().unwrap_or("").trim()
            );
        }

        let oss_resource_str = get_oss_resource_str(bucket, object, oss_resources);
        let sign_str = format!(
            "{}\n{}\n{}\n{}\n{}{}",
            verb, content_md5, content_type, date, oss_headers_str, oss_resource_str
        );

        let mut hasher =
            HmacSha1::new_from_slice(key_secret.as_bytes()).expect("HMAC accepts keys of any size");
        hasher.update(sign_str.as_bytes());

        STANDARD.encode(hasher.finalize().into_bytes())
    }

    fn oss_sign(
        &self,
        verb: &str,
        key_id: &str,
        key_secret: &str,
        bucket: &str,
        object: &str,
        oss_resources: &str,
        headers: &HeaderMap,
    ) -> String {
        let sign_str_base64 = self.sign(verb, key_secret, bucket, object, oss_resources, headers);
        format!("OSS {}:{}", key_id, sign_str_base64)
    }
}

#[inline]
fn get_oss_resource_str(bucket: &str, object: &str, oss_resources: &str) -> String {
    let oss_resources = if !oss_resources.is_empty() {
        String::from("?") + oss_resources
    } else {
        String::new()
    };
    if bucket.is_empty() {
        format!("/{}{}", bucket, oss_resources)
    } else {
        format!("/{}/{}{}", bucket, object, oss_resources)
    }
}
