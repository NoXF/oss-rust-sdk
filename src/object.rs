use quick_xml::{Reader, events::Event};
use reqwest::header::{DATE, HeaderMap, HeaderValue};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use crate::auth::Auth;
use crate::oss::RequestType;

use super::errors::{Error, ObjectError};
use super::oss::OSS;
use super::utils::*;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct CommonPrefix {
    prefix: String,
}

impl CommonPrefix {
    pub fn new(prefix: String) -> Self {
        Self { prefix }
    }

    pub fn prefix(&self) -> &str {
        &self.prefix
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ListObjects {
    name: String,
    #[serde(default)]
    delimiter: String,
    prefix: String,
    marker: String,
    max_keys: String,
    is_truncated: bool,

    #[serde(default)]
    contents: Vec<Object>,
    #[serde(default)]
    common_prefixes: Vec<CommonPrefix>,
}

impl ListObjects {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        name: String,
        delimiter: String,
        prefix: String,
        marker: String,
        max_keys: String,
        is_truncated: bool,

        contents: Vec<Object>,
        common_prefixes: Vec<CommonPrefix>,
    ) -> Self {
        ListObjects {
            name,
            delimiter,
            prefix,
            marker,
            max_keys,
            is_truncated,

            contents,
            common_prefixes,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn delimiter(&self) -> &str {
        &self.delimiter
    }

    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    pub fn marker(&self) -> &str {
        &self.marker
    }

    pub fn max_keys(&self) -> &str {
        &self.max_keys
    }

    pub fn is_truncated(&self) -> bool {
        self.is_truncated
    }

    pub fn contents(&self) -> &Vec<Object> {
        &self.contents
    }

    pub fn common_prefixes(&self) -> &Vec<CommonPrefix> {
        &self.common_prefixes
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "PascalCase")]
pub struct Owner {
    #[serde(alias = "ID")]
    pub id: String,
    pub display_name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Object {
    key: String,
    last_modified: String,
    size: usize,
    #[serde(rename = "ETag")]
    e_tag: String,
    r#type: String,
    storage_class: String,
    owner: Owner,
}

impl Object {
    pub fn new(
        key: String,
        last_modified: String,
        size: usize,

        e_tag: String,
        r#type: String,
        storage_class: String,
        owner: Owner,
    ) -> Self {
        Object {
            key,
            last_modified,
            size,
            e_tag,
            r#type,
            storage_class,
            owner,
        }
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn last_modified(&self) -> &str {
        &self.last_modified
    }

    pub fn size(&self) -> usize {
        self.size
    }

    pub fn e_tag(&self) -> &str {
        &self.e_tag
    }

    pub fn r#type(&self) -> &str {
        &self.r#type
    }

    pub fn storage_class(&self) -> &str {
        &self.storage_class
    }

    pub fn id(&self) -> &str {
        &self.owner.id
    }

    pub fn display_name(&self) -> &str {
        &self.owner.display_name
    }
}

trait PrivateObjectAPI {
    fn generate_presigned_path<S1>(&self, object_name: S1, expires: usize) -> String
    where
        S1: AsRef<str> + Send;
}

pub trait ObjectAPI {
    fn list_object<S, H, R>(&self, headers: H, resources: R) -> Result<ListObjects, Error>
    where
        S: AsRef<str>,
        H: Into<Option<HashMap<S, S>>>,
        R: Into<Option<HashMap<S, Option<S>>>>;

    fn get_object<S1, S2, H, R>(
        &self,
        object_name: S1,
        headers: H,
        resources: R,
    ) -> Result<Vec<u8>, Error>
    where
        S1: AsRef<str>,
        S2: AsRef<str>,
        H: Into<Option<HashMap<S2, S2>>>,
        R: Into<Option<HashMap<S2, Option<S2>>>>;

    fn get_object_acl<S>(&self, object_name: S) -> Result<String, Error>
    where
        S: AsRef<str>;

    fn put_object_from_file<S1, S2, S3, H, R>(
        &self,
        file: S1,
        object_name: S2,
        headers: H,
        resources: R,
    ) -> Result<(), Error>
    where
        S1: AsRef<str>,
        S2: AsRef<str>,
        S3: AsRef<str>,
        H: Into<Option<HashMap<S3, S3>>>,
        R: Into<Option<HashMap<S3, Option<S3>>>>;

    fn put_object_from_buffer<S1, S2, H, R>(
        &self,
        buf: &[u8],
        object_name: S1,
        headers: H,
        resources: R,
    ) -> Result<(), Error>
    where
        S1: AsRef<str>,
        S2: AsRef<str>,
        H: Into<Option<HashMap<S2, S2>>>,
        R: Into<Option<HashMap<S2, Option<S2>>>>;

    /// Legacy V1 GET URL with an absolute Unix expiration timestamp.
    /// Always uses V1, even on a V4 client. For V4 use `OSS::get_object_signed_url_v4`.
    fn get_object_signed_url<S1>(&self, object_name: S1, expires: usize) -> String
    where
        S1: AsRef<str> + Send;

    fn copy_object_from_object<S1, S2, S3, H, R>(
        &self,
        src: S1,
        dest: S2,
        headers: H,
        resources: R,
    ) -> Result<(), Error>
    where
        S1: AsRef<str>,
        S2: AsRef<str>,
        S3: AsRef<str>,
        H: Into<Option<HashMap<S3, S3>>>,
        R: Into<Option<HashMap<S3, Option<S3>>>>;

    fn delete_object<S>(&self, object_name: S) -> Result<(), Error>
    where
        S: AsRef<str>;
}

impl<'a> PrivateObjectAPI for OSS<'a> {
    fn generate_presigned_path<S1>(&self, object_name: S1, expires: usize) -> String
    where
        S1: AsRef<str> + Send,
    {
        let object_name = object_name.as_ref();
        let mut headers = HeaderMap::new();
        headers.insert(DATE, HeaderValue::from_str(&expires.to_string()).unwrap());
        let token_query = self
            .security_token()
            .map(|token| format!("security-token={token}"));
        let signature = self.sign(
            RequestType::Get.as_str(),
            self.key_secret(),
            self.bucket(),
            object_name,
            token_query.as_deref().unwrap_or_default(),
            &headers,
        );
        let mut path = format!(
            "/{}?Expires={}&OSSAccessKeyId={}&Signature={}",
            crate::oss::encode_object_path(object_name),
            expires,
            urlencoding::encode(self.key_id()),
            urlencoding::encode(&signature)
        );
        if let Some(token) = self.security_token() {
            path.push_str(&format!("&security-token={}", urlencoding::encode(token)));
        }
        path
    }
}

impl<'a> ObjectAPI for OSS<'a> {
    fn list_object<S, H, R>(&self, headers: H, resources: R) -> Result<ListObjects, Error>
    where
        S: AsRef<str>,
        H: Into<Option<HashMap<S, S>>>,
        R: Into<Option<HashMap<S, Option<S>>>>,
    {
        let (host, headers) =
            self.build_request(RequestType::Get, String::new(), headers, resources)?;

        let resp = self.blocking_client()?.get(&host).headers(headers).send()?;

        let body = resp.error_for_status()?.text()?;
        let list_objects = quick_xml::de::from_str::<ListObjects>(&body)?;

        Ok(list_objects)
    }

    fn get_object<S1, S2, H, R>(
        &self,
        object_name: S1,
        headers: H,
        resources: R,
    ) -> Result<Vec<u8>, Error>
    where
        S1: AsRef<str>,
        S2: AsRef<str>,
        H: Into<Option<HashMap<S2, S2>>>,
        R: Into<Option<HashMap<S2, Option<S2>>>>,
    {
        let (host, headers) =
            self.build_request(RequestType::Get, object_name, headers, resources)?;

        let mut resp = self.blocking_client()?.get(&host).headers(headers).send()?;
        let mut buf: Vec<u8> = vec![];

        if resp.status().is_success() {
            resp.copy_to(&mut buf)?;
            Ok(buf)
        } else {
            Err(Error::Object(ObjectError::GetError {
                msg: format!("can not get object, status code: {}", resp.status()),
            }))
        }
    }

    fn get_object_acl<S>(&self, object_name: S) -> Result<String, Error>
    where
        S: AsRef<str>,
    {
        let object_name = object_name.as_ref();
        let mut params: HashMap<&str, Option<&str>> = HashMap::new();
        params.insert("acl", None);
        let result = String::from_utf8(self.get_object(object_name, None, Some(params))?)?;
        let mut reader = Reader::from_str(&result);
        reader.config_mut().trim_text(true);
        let mut grant = String::new();

        loop {
            match reader.read_event() {
                Ok(Event::Start(ref e)) if e.name().as_ref() == "Grant" => {
                    grant = reader.read_text(e.name())?.to_string();
                }
                Ok(Event::Eof) => break,
                Err(e) => return Err(e.into()),
                _ => (),
            }
        }

        Ok(grant)
    }

    fn get_object_signed_url<S1>(&self, object_name: S1, expires: usize) -> String
    where
        S1: AsRef<str> + Send,
    {
        format!(
            "{}{}",
            self.host(self.bucket(), "", "").trim_end_matches('/'),
            self.generate_presigned_path(object_name, expires)
        )
    }

    fn put_object_from_file<S1, S2, S3, H, R>(
        &self,
        file: S1,
        object_name: S2,
        headers: H,
        resources: R,
    ) -> Result<(), Error>
    where
        S1: AsRef<str>,
        S2: AsRef<str>,
        S3: AsRef<str>,
        H: Into<Option<HashMap<S3, S3>>>,
        R: Into<Option<HashMap<S3, Option<S3>>>>,
    {
        let (host, headers) =
            self.build_request(RequestType::Put, object_name, headers, resources)?;

        let buf = load_file(file)?;

        let resp = self
            .blocking_client()?
            .put(&host)
            .headers(headers)
            .body(buf)
            .send()?;

        if resp.status().is_success() {
            Ok(())
        } else {
            Err(Error::Object(ObjectError::PutError {
                msg: format!("can not put object, status code: {}", resp.status()),
            }))
        }
    }

    fn put_object_from_buffer<S1, S2, H, R>(
        &self,
        buf: &[u8],
        object_name: S1,
        headers: H,
        resources: R,
    ) -> Result<(), Error>
    where
        S1: AsRef<str>,
        S2: AsRef<str>,
        H: Into<Option<HashMap<S2, S2>>>,
        R: Into<Option<HashMap<S2, Option<S2>>>>,
    {
        let (host, headers) =
            self.build_request(RequestType::Put, object_name, headers, resources)?;

        let resp = self
            .blocking_client()?
            .put(&host)
            .headers(headers)
            .body(buf.to_owned())
            .send()?;

        if resp.status().is_success() {
            Ok(())
        } else {
            Err(Error::Object(ObjectError::PutError {
                msg: format!("can not put object, status code: {}", resp.status()),
            }))
        }
    }

    fn copy_object_from_object<S1, S2, S3, H, R>(
        &self,
        src: S1,
        object_name: S2,
        headers: H,
        resources: R,
    ) -> Result<(), Error>
    where
        S1: AsRef<str>,
        S2: AsRef<str>,
        S3: AsRef<str>,
        H: Into<Option<HashMap<S3, S3>>>,
        R: Into<Option<HashMap<S3, Option<S3>>>>,
    {
        let (host, headers) = self.build_copy_request(src, object_name, headers, resources)?;

        let resp = self.blocking_client()?.put(&host).headers(headers).send()?;

        if resp.status().is_success() {
            Ok(())
        } else {
            Err(Error::Object(ObjectError::CopyError {
                msg: format!("can not copy object, status code: {}", resp.status()),
            }))
        }
    }

    fn delete_object<S>(&self, object_name: S) -> Result<(), Error>
    where
        S: AsRef<str>,
    {
        let headers = HashMap::<String, String>::new();
        let (host, headers) =
            self.build_request(RequestType::Delete, object_name, Some(headers), None)?;

        let resp = self
            .blocking_client()?
            .delete(&host)
            .headers(headers)
            .send()?;

        if resp.status().is_success() {
            Ok(())
        } else {
            Err(Error::Object(ObjectError::DeleteError {
                msg: format!("can not delete object, status code: {}", resp.status()),
            }))
        }
    }
}
