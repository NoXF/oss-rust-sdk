use reqwest::Client;
use reqwest::header::{DATE, HeaderMap};
use std::borrow::Cow;
use std::collections::HashMap;
use std::str;
use std::time::{Duration, SystemTime};

use crate::errors::ObjectError;

use super::auth::*;
use super::errors::Error;
use super::utils::*;

const RESOURCES: [&str; 50] = [
    "acl",
    "uploads",
    "location",
    "cors",
    "logging",
    "website",
    "referer",
    "lifecycle",
    "delete",
    "append",
    "tagging",
    "objectMeta",
    "uploadId",
    "partNumber",
    "security-token",
    "position",
    "img",
    "style",
    "styleName",
    "replication",
    "replicationProgress",
    "replicationLocation",
    "cname",
    "bucketInfo",
    "comp",
    "qos",
    "live",
    "status",
    "vod",
    "startTime",
    "endTime",
    "symlink",
    "x-oss-process",
    "response-content-type",
    "response-content-language",
    "response-expires",
    "response-cache-control",
    "response-content-disposition",
    "response-content-encoding",
    "udf",
    "udfName",
    "udfImage",
    "udfId",
    "udfImageDesc",
    "udfApplication",
    "comp",
    "udfApplicationLog",
    "restore",
    "callback",
    "callback-var",
];

#[derive(Clone)]
pub struct OSS<'a> {
    key_id: Cow<'a, str>,
    key_secret: Cow<'a, str>,
    endpoint: Cow<'a, str>,
    bucket: Cow<'a, str>,

    pub(crate) http_client: Client,
    opts: Options,
    region: Option<String>,
    security_token: Option<reqwest::header::HeaderValue>,
}

#[derive(Clone, Debug, Default)]
pub struct Options {
    pub pool_max_idle_per_host: Option<usize>,
    pub timeout: Option<Duration>,
}

impl<'a> OSS<'a> {
    pub fn new<S>(key_id: S, key_secret: S, endpoint: S, bucket: S) -> Self
    where
        S: Into<Cow<'a, str>>,
    {
        Self::new_with_opts(key_id, key_secret, endpoint, bucket, Default::default())
    }

    pub fn new_with_opts<S>(key_id: S, key_secret: S, endpoint: S, bucket: S, opts: Options) -> Self
    where
        S: Into<Cow<'a, str>>,
    {
        Self::try_new(key_id, key_secret, endpoint, bucket, opts).expect("Build http client failed")
    }

    fn try_new<S>(
        key_id: S,
        key_secret: S,
        endpoint: S,
        bucket: S,
        opts: Options,
    ) -> Result<Self, Error>
    where
        S: Into<Cow<'a, str>>,
    {
        let mut builder = Client::builder().redirect(reqwest::redirect::Policy::none());
        if let Some(timeout) = opts.timeout {
            builder = builder.timeout(timeout);
        }
        if let Some(max_per_host) = opts.pool_max_idle_per_host {
            builder = builder.pool_max_idle_per_host(max_per_host);
        }

        let http_client = builder.build()?;
        Ok(OSS {
            key_id: key_id.into(),
            key_secret: key_secret.into(),
            endpoint: endpoint.into(),
            bucket: bucket.into(),
            http_client,
            opts,
            region: None,
            security_token: None,
        })
    }

    /// Create a V4 client. Region must be the bucket's region ID (e.g. `cn-hangzhou`).
    /// Existing `new` and `new_with_opts` constructors continue to select V1.
    pub fn new_v4<S>(
        key_id: S,
        key_secret: S,
        endpoint: S,
        bucket: S,
        region: impl AsRef<str>,
    ) -> Result<Self, Error>
    where
        S: Into<Cow<'a, str>>,
    {
        Self::new_v4_with_opts(
            key_id,
            key_secret,
            endpoint,
            bucket,
            region,
            Options::default(),
        )
    }

    pub fn new_v4_with_opts<S>(
        key_id: S,
        key_secret: S,
        endpoint: S,
        bucket: S,
        region: impl AsRef<str>,
        opts: Options,
    ) -> Result<Self, Error>
    where
        S: Into<Cow<'a, str>>,
    {
        let region = region.as_ref();
        if region.is_empty()
            || !region
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        {
            return Err(Error::Signing(
                "V4 requires a region ID such as cn-hangzhou".into(),
            ));
        }
        let mut client = Self::try_new(key_id, key_secret, endpoint, bucket, opts)?;
        client.region = Some(region.to_owned());
        Ok(client)
    }

    /// Attach an STS token to requests and V4 presigned URLs. Credentials are not auto-refreshed.
    pub fn with_security_token(mut self, token: impl AsRef<str>) -> Result<Self, Error> {
        if token.as_ref().is_empty() {
            return Err(Error::Signing("security token must not be empty".into()));
        }
        let mut token: reqwest::header::HeaderValue = token.as_ref().parse()?;
        token
            .to_str()
            .map_err(|_| Error::Signing("security token must contain ASCII text".into()))?;
        token.set_sensitive(true);
        self.security_token = Some(token);
        Ok(self)
    }

    pub(crate) fn security_token(&self) -> Option<&str> {
        self.security_token
            .as_ref()
            .and_then(|token| token.to_str().ok())
    }

    /// `None` denotes a V1 client; `Some(region)` denotes a V4 client.
    pub fn region(&self) -> Option<&str> {
        self.region.as_deref()
    }

    /// Generate a V4 GET URL valid for a relative duration (whole seconds).
    /// Requires a V4 client. Maximum: 7 days, or 12 hours with an STS token.
    /// STS credentials may expire sooner. This method never falls back to V1.
    pub fn get_object_signed_url_v4(
        &self,
        object: impl AsRef<str>,
        valid_for: Duration,
    ) -> Result<String, Error> {
        self.presign_v4_at(object.as_ref(), valid_for, SystemTime::now())
    }

    pub(crate) fn presign_v4_at(
        &self,
        object: &str,
        valid_for: Duration,
        now: SystemTime,
    ) -> Result<String, Error> {
        use crate::auth_v4;
        let region = self.region.as_deref().ok_or_else(|| {
            Error::Signing("V4 presigning requires a V4 client with an explicit region".into())
        })?;
        let max = if self.security_token.is_some() {
            43_200
        } else {
            604_800
        };
        if valid_for.subsec_nanos() != 0 || !(1..=max).contains(&valid_for.as_secs()) {
            return Err(Error::Signing(format!(
                "V4 URL validity must be 1..={max} whole seconds"
            )));
        }
        let timestamp = v4_timestamp(now);
        let mut params = HashMap::from([
            ("x-oss-date".to_owned(), Some(timestamp.clone())),
            (
                "x-oss-expires".to_owned(),
                Some(valid_for.as_secs().to_string()),
            ),
            (
                "x-oss-signature-version".to_owned(),
                Some(auth_v4::ALGORITHM.to_owned()),
            ),
            (
                "x-oss-credential".to_owned(),
                Some(format!(
                    "{}/{}",
                    self.key_id(),
                    auth_v4::scope(&timestamp, region)
                )),
            ),
        ]);
        if let Some(token) = &self.security_token {
            params.insert(
                "x-oss-security-token".into(),
                Some(
                    token
                        .to_str()
                        .map_err(|_| Error::Signing("invalid security token".into()))?
                        .to_owned(),
                ),
            );
        }
        let canonical = auth_v4::canonical_request(
            "GET",
            self.bucket(),
            object,
            &auth_v4::query(&params),
            &HeaderMap::new(),
        )?;
        let signature = auth_v4::signature(self.key_secret(), region, &timestamp, &canonical);
        params.insert("x-oss-signature".into(), Some(signature));
        Ok(self.host(self.bucket(), object, &auth_v4::query(&params)))
    }

    fn sign_headers<S: AsRef<str>>(
        &self,
        method: &str,
        bucket: &str,
        object: &str,
        params: &HashMap<S, Option<S>>,
        headers: &mut HeaderMap,
    ) -> Result<(), Error> {
        if let Some(token) = &self.security_token {
            headers.insert("x-oss-security-token", token.clone());
        }
        let authorization = if let Some(region) = &self.region {
            use crate::auth_v4;
            let timestamp = v4_timestamp(SystemTime::now());
            headers.insert("x-oss-date", timestamp.parse()?);
            headers.insert("x-oss-content-sha256", auth_v4::PAYLOAD.parse()?);
            let canonical = auth_v4::canonical_request(
                method,
                bucket,
                object,
                &auth_v4::query(params),
                headers,
            )?;
            let signature = auth_v4::signature(self.key_secret(), region, &timestamp, &canonical);
            format!(
                "{} Credential={}/{}, Signature={signature}",
                auth_v4::ALGORITHM,
                self.key_id(),
                auth_v4::scope(&timestamp, region)
            )
        } else {
            self.oss_sign(
                method,
                self.key_id(),
                self.key_secret(),
                bucket,
                object,
                &self.get_resources_str(params),
                headers,
            )
        };
        let mut value: reqwest::header::HeaderValue = authorization.parse()?;
        value.set_sensitive(true);
        headers.insert("Authorization", value);
        Ok(())
    }

    pub fn bucket(&self) -> &str {
        &self.bucket
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    pub fn key_id(&self) -> &str {
        &self.key_id
    }

    pub fn key_secret(&self) -> &str {
        &self.key_secret
    }

    /// Change the bucket. For V4, the new bucket must be in the same region.
    /// Create a new V4 client to change regions.
    pub fn set_bucket(&mut self, bucket: &'a str) {
        self.bucket = bucket.into()
    }

    pub fn host(&self, bucket: &str, object: &str, resources_str: &str) -> String {
        let endpoint = self.endpoint.trim_end_matches('/');
        let (scheme, endpoint) = endpoint.split_once("://").unwrap_or(("https", endpoint));
        let authority = if bucket.is_empty() {
            endpoint.to_owned()
        } else {
            format!("{bucket}.{endpoint}")
        };
        let path = encode_object_path(object);
        let query = if resources_str.is_empty() {
            String::new()
        } else {
            format!("?{resources_str}")
        };
        format!("{scheme}://{authority}/{path}{query}")
    }

    pub fn date(&self) -> String {
        httpdate::fmt_http_date(SystemTime::now())
    }

    pub(crate) fn blocking_client(&self) -> Result<reqwest::blocking::Client, Error> {
        let mut builder =
            reqwest::blocking::Client::builder().redirect(reqwest::redirect::Policy::none());
        if let Some(timeout) = self.opts.timeout {
            builder = builder.timeout(timeout);
        }
        if let Some(max) = self.opts.pool_max_idle_per_host {
            builder = builder.pool_max_idle_per_host(max);
        }
        Ok(builder.build()?)
    }

    pub(crate) fn build_copy_request<S1, S2, S3, H, R>(
        &self,
        src: S1,
        dest: S2,
        headers: H,
        resources: R,
    ) -> Result<(String, HeaderMap), Error>
    where
        S1: AsRef<str>,
        S2: AsRef<str>,
        S3: AsRef<str>,
        H: Into<Option<HashMap<S3, S3>>>,
        R: Into<Option<HashMap<S3, Option<S3>>>>,
    {
        let mut headers: HashMap<String, String> = headers
            .into()
            .unwrap_or_default()
            .into_iter()
            .filter(|(key, _)| !key.as_ref().eq_ignore_ascii_case("x-oss-copy-source"))
            .map(|(k, v)| (k.as_ref().to_owned(), v.as_ref().to_owned()))
            .collect();
        headers.insert("x-oss-copy-source".into(), src.as_ref().to_owned());
        let resources = resources.into().map(|r| {
            r.into_iter()
                .map(|(k, v)| (k.as_ref().to_owned(), v.map(|v| v.as_ref().to_owned())))
                .collect::<HashMap<_, _>>()
        });
        self.build_request(RequestType::Put, dest, headers, resources)
    }

    pub(crate) fn build_service_request<S: AsRef<str>>(
        &self,
        resources: Option<HashMap<S, Option<S>>>,
    ) -> Result<(String, HeaderMap), Error> {
        let resources = resources.unwrap_or_default();
        let host = self.host("", "", &self.get_params_str(&resources));
        let mut headers = HeaderMap::new();
        headers.insert(DATE, self.date().parse()?);
        self.sign_headers("GET", "", "", &resources, &mut headers)?;
        Ok((host, headers))
    }

    pub fn get_resources_str<S>(&self, params: &HashMap<S, Option<S>>) -> String
    where
        S: AsRef<str>,
    {
        let mut resources: Vec<(&S, &Option<S>)> = params
            .iter()
            .filter(|(k, _)| RESOURCES.contains(&k.as_ref()))
            .collect();
        resources.sort_by(|a, b| a.0.as_ref().cmp(b.0.as_ref()));
        let mut result = String::new();
        for (k, v) in resources {
            if !result.is_empty() {
                result += "&";
            }
            if let Some(vv) = v {
                result += &format!("{}={}", k.as_ref().to_owned(), vv.as_ref());
            } else {
                result += k.as_ref();
            }
        }
        result
    }

    pub fn get_params_str<S>(&self, params: &HashMap<S, Option<S>>) -> String
    where
        S: AsRef<str>,
    {
        if self.region.is_some() {
            return crate::auth_v4::query(params);
        }
        let mut resources: Vec<(&S, &Option<S>)> = params.iter().collect();
        resources.sort_by(|a, b| a.0.as_ref().cmp(b.0.as_ref()));
        let mut result = String::new();
        for (k, v) in resources {
            if !result.is_empty() {
                result += "&";
            }
            if let Some(vv) = v {
                result += &format!(
                    "{}={}",
                    urlencoding::encode(k.as_ref()),
                    urlencoding::encode(vv.as_ref())
                );
            } else {
                result += &urlencoding::encode(k.as_ref());
            }
        }
        result
    }

    /// Build a request. Return url and header for reqwest client builder.
    pub fn build_request<S1, S2, H, R>(
        &self,
        req_type: RequestType,
        object_name: S1,
        headers: H,
        resources: R,
    ) -> Result<(String, HeaderMap), Error>
    where
        S1: AsRef<str>,
        S2: AsRef<str>,
        H: Into<Option<HashMap<S2, S2>>>,
        R: Into<Option<HashMap<S2, Option<S2>>>>,
    {
        let object_name = object_name.as_ref();
        let resources = resources.into().unwrap_or_default();
        let params_str = self.get_params_str(&resources);

        let host = self.host(self.bucket(), object_name, &params_str);
        let date = self.date();
        let mut headers = if let Some(h) = headers.into() {
            to_headers(h)?
        } else {
            HeaderMap::new()
        };
        headers.insert(DATE, date.parse()?);
        self.sign_headers(
            req_type.as_str(),
            self.bucket(),
            object_name,
            &resources,
            &mut headers,
        )?;

        Ok((host, headers))
    }
}

pub enum RequestType {
    Get,
    Put,
    Post,
    Delete,
    Head,
}

impl RequestType {
    pub(crate) fn as_str(&self) -> &str {
        match self {
            RequestType::Get => "GET",
            RequestType::Put => "PUT",
            RequestType::Post => "POST",
            RequestType::Delete => "DELETE",
            RequestType::Head => "HEAD",
        }
    }
}

#[derive(Debug)]
pub struct ObjectMeta {
    /// The last modified time
    pub last_modified: SystemTime,
    /// The size in bytes of the object
    pub size: usize,
    /// 128-bits RFC 1864 MD5. This field only presents in normal file. Multipart and append-able file will have empty md5.
    pub md5: String,
}

impl ObjectMeta {
    pub fn from_header_map(header: &HeaderMap) -> Result<Self, Error> {
        let getter = |key: &str| -> Result<&str, Error> {
            let value = header
                .get(key)
                .ok_or_else(|| {
                    Error::Object(ObjectError::HeadError {
                        msg: format!(
                            "can not find {} in head response, response header: {:?}",
                            key, header
                        ),
                    })
                })?
                .to_str()
                .map_err(|_| {
                    Error::Object(ObjectError::HeadError {
                        msg: format!("header entry {} contains invalid ASCII code", key),
                    })
                })?;
            Ok(value)
        };

        let last_modified = httpdate::parse_http_date(getter("Last-Modified")?).map_err(|e| {
            Error::Object(ObjectError::HeadError {
                msg: format!("cannot parse to system time: {}", e),
            })
        })?;
        let size = getter("Content-Length")?.parse().map_err(|e| {
            Error::Object(ObjectError::HeadError {
                msg: format!("cannot parse to number: {}", e),
            })
        })?;
        let md5 = if header.contains_key("Content-Md5") {
            getter("Content-Md5")?.to_string()
        } else {
            String::new()
        };

        Ok(Self {
            last_modified,
            size,
            md5,
        })
    }
}

impl std::fmt::Debug for OSS<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OSS")
            .field("key_id", &"[REDACTED]")
            .field("key_secret", &"[REDACTED]")
            .field("endpoint", &self.endpoint)
            .field("bucket", &self.bucket)
            .finish_non_exhaustive()
    }
}

pub(crate) fn encode_object_path(object: &str) -> String {
    object
        .split('/')
        .map(|segment| urlencoding::encode(segment).into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

fn v4_timestamp(now: SystemTime) -> String {
    let date: chrono::DateTime<chrono::Utc> = now.into();
    date.format("%Y%m%dT%H%M%SZ").to_string()
}
