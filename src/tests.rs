use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;
use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderValue};

use crate::auth::Auth;
use crate::errors::{Error, ObjectError};
use crate::oss::{OSS, ObjectMeta, Options, RequestType};

fn client() -> OSS<'static> {
    OSS::new("key", "secret", "https://oss.example.com", "bucket")
}

// One local request per server; no OSS account or external network is required.
fn server(status: &str, headers: &str, body: &str) -> (String, thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n{body}",
        body.len()
    );
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut request = Vec::new();
        let mut buf = [0; 4096];
        loop {
            let count = stream.read(&mut buf).unwrap();
            assert!(count > 0);
            request.extend_from_slice(&buf[..count]);
            if request.windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        stream.write_all(response.as_bytes()).unwrap();
        String::from_utf8(request).unwrap()
    });
    (endpoint, handle)
}

#[test]
fn request_encodes_path_and_query_without_changing_signed_resources() {
    let oss = client();
    let params = HashMap::from([("prefix", Some("a &中")), ("uploadId", Some("a+b/="))]);
    let (url, _) = oss
        .build_request(RequestType::Get, "dir/a ?#%中", None, params.clone())
        .unwrap();
    assert_eq!(
        url,
        "https://bucket.oss.example.com/dir/a%20%3F%23%25%E4%B8%AD?prefix=a%20%26%E4%B8%AD&uploadId=a%2Bb%2F%3D"
    );
    assert_eq!(oss.get_resources_str(&params), "uploadId=a+b/=");
}

#[test]
fn endpoints_and_presigned_urls_have_one_scheme() {
    use crate::object::ObjectAPI;
    for endpoint in ["oss.example.com", "https://oss.example.com/"] {
        let oss = OSS::new("key", "secret", endpoint, "bucket");
        assert_eq!(
            oss.host("bucket", "dir/file", ""),
            "https://bucket.oss.example.com/dir/file"
        );
        assert!(
            oss.get_object_signed_url("dir/a #", 123)
                .starts_with("https://bucket.oss.example.com/dir/a%20%23?Expires=123&")
        );
    }
    let oss = OSS::new("key", "secret", "http://oss.example.com", "bucket");
    assert!(
        oss.get_object_signed_url("file", 123)
            .starts_with("http://bucket.oss.example.com/file?")
    );
}

#[test]
fn debug_redacts_credentials() {
    let oss = OSS::new(
        "sensitive-id",
        "sensitive-secret",
        "oss.example.com",
        "bucket",
    );
    let debug = format!("{oss:?}");
    assert!(!debug.contains("sensitive"));
    assert!(debug.contains("REDACTED"));
}

#[test]
fn copy_source_is_signed_before_sending() {
    let oss = client();
    let (_, headers) = oss
        .build_copy_request("/source/file", "dest", None::<HashMap<&str, &str>>, None)
        .unwrap();
    let expected = oss.oss_sign("PUT", "key", "secret", "bucket", "dest", "", &headers);
    assert_eq!(headers["authorization"], expected);
    assert_eq!(headers["x-oss-copy-source"], "/source/file");
    let mut without_source = headers.clone();
    without_source.remove("x-oss-copy-source");
    assert_ne!(
        expected,
        oss.oss_sign(
            "PUT",
            "key",
            "secret",
            "bucket",
            "dest",
            "",
            &without_source
        )
    );
}

#[test]
fn signature_uses_md5_verbatim_and_only_oss_prefix_headers() {
    let mut headers = HeaderMap::new();
    headers.insert(
        "date",
        HeaderValue::from_static("Thu, 17 Nov 2005 18:49:58 GMT"),
    );
    headers.insert(
        "content-md5",
        HeaderValue::from_static("eB5eJF1ptWaXm4bijSPyxw=="),
    );
    headers.insert("content-type", HeaderValue::from_static("text/html"));
    headers.insert("x-oss-meta-author", HeaderValue::from_static("foo@bar.com"));
    headers.insert("not-x-oss-header", HeaderValue::from_static("ignored"));
    assert_eq!(
        client().sign("PUT", "secret", "bucket", "object", "", &headers),
        "nR7VHs2/CkXKNfpQh38TciR7Jbo="
    );
    headers.insert(
        "x-oss-date",
        HeaderValue::from_static("Fri, 18 Nov 2005 18:49:58 GMT"),
    );
    let signature = client().sign("PUT", "secret", "bucket", "object", "", &headers);
    headers.insert("date", HeaderValue::from_static("ignored"));
    assert_eq!(
        signature,
        client().sign("PUT", "secret", "bucket", "object", "", &headers)
    );
}

#[test]
fn bucket_xml_uses_nested_bucket_elements() {
    let xml = "<ListAllMyBucketsResult><Owner><ID>id</ID><DisplayName>owner</DisplayName></Owner><Buckets><Bucket><Name>one</Name></Bucket><Bucket><Name>two</Name></Bucket></Buckets></ListAllMyBucketsResult>";
    let buckets: crate::service::ListBuckets = quick_xml::de::from_str(xml).unwrap();
    assert_eq!(buckets.id(), "id");
    assert_eq!(
        buckets
            .buckets()
            .iter()
            .map(|b| b.name())
            .collect::<Vec<_>>(),
        ["one", "two"]
    );
    let roundtrip = quick_xml::se::to_string(&buckets).unwrap();
    let parsed: crate::service::ListBuckets = quick_xml::de::from_str(&roundtrip).unwrap();
    assert_eq!(parsed.buckets().len(), 2);
    let empty: crate::service::ListBuckets = quick_xml::de::from_str("<ListAllMyBucketsResult><Owner><ID>id</ID><DisplayName>owner</DisplayName></Owner><Buckets/></ListAllMyBucketsResult>").unwrap();
    assert!(empty.buckets().is_empty());
}

#[test]
fn object_xml_allows_missing_delimiter_and_reads_etag() {
    let xml = "<ListBucketResult><Name>b</Name><Prefix/><Marker/><MaxKeys>100</MaxKeys><IsTruncated>false</IsTruncated><Contents><Key>k</Key><LastModified>date</LastModified><ETag>etag</ETag><Type>Normal</Type><Size>5</Size><StorageClass>Standard</StorageClass><Owner><ID>id</ID><DisplayName>name</DisplayName></Owner></Contents></ListBucketResult>";
    let objects: crate::object::ListObjects = quick_xml::de::from_str(xml).unwrap();
    assert_eq!(objects.contents()[0].e_tag(), "etag");
    assert_eq!(objects.delimiter(), "");
    let result: crate::multi_part::CompleteMultipartUploadResult = quick_xml::de::from_str("<CompleteMultipartUploadResult><Location>url</Location><Bucket>b</Bucket><Key>k</Key><ETag>etag</ETag></CompleteMultipartUploadResult>").unwrap();
    assert_eq!(result.e_tag, "etag");
}

#[test]
fn head_allows_absent_md5_but_rejects_invalid_size() {
    let mut headers = HeaderMap::new();
    headers.insert(
        "last-modified",
        HeaderValue::from_static("Thu, 17 Nov 2005 18:49:58 GMT"),
    );
    headers.insert("content-length", HeaderValue::from_static("10"));
    let meta = ObjectMeta::from_header_map(&headers).unwrap();
    assert_eq!(meta.size, 10);
    assert_eq!(meta.md5, "");
    headers.insert("content-length", HeaderValue::from_static("bad"));
    assert!(ObjectMeta::from_header_map(&headers).is_err());
}

#[test]
fn blocking_list_sends_parameters_and_reports_http_errors() {
    use crate::service::ServiceAPI;
    let (endpoint, server) = server("403 Forbidden", "", "<Error/>");
    let oss = OSS::new("key", "secret", &endpoint, "");
    let err = oss
        .list_bucket(HashMap::from([("prefix", Some("a &b"))]))
        .unwrap_err();
    assert!(matches!(err, Error::Reqwest(ref e) if e.status().unwrap().as_u16() == 403));
    assert!(
        server
            .join()
            .unwrap()
            .starts_with("GET /?prefix=a%20%26b HTTP/1.1")
    );
}

#[tokio::test]
async fn async_list_sends_parameters_and_reports_http_errors() {
    use crate::async_service::ServiceAPI;
    let (endpoint, server) = server("403 Forbidden", "", "<Error/>");
    let oss = OSS::new("key", "secret", &endpoint, "");
    let err = oss
        .list_bucket(HashMap::from([("prefix", Some("a &b"))]))
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Reqwest(ref e) if e.status().unwrap().as_u16() == 403));
    assert!(
        server
            .join()
            .unwrap()
            .starts_with("GET /?prefix=a%20%26b HTTP/1.1")
    );
}

#[tokio::test]
async fn upload_part_without_etag_returns_error() {
    use crate::async_object::AsyncObjectAPI;
    let (endpoint, server) = server("200 OK", "", "");
    let oss = OSS::new("key", "secret", &endpoint, "");
    let err = oss
        .upload_part(b"", "file", None::<HashMap<&str, &str>>, None)
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Object(ObjectError::PutError { .. })));
    server.join().unwrap();
}

#[test]
fn malformed_acl_returns_error_instead_of_panicking() {
    use crate::object::ObjectAPI;
    let (endpoint, server) = server("200 OK", "", "<AccessControlPolicy></Wrong>");
    let oss = OSS::new("key", "secret", &endpoint, "");
    assert!(matches!(oss.get_object_acl("file"), Err(Error::Qxml(_))));
    server.join().unwrap();
}

#[test]
fn blocking_requests_honor_timeout() {
    use crate::object::ObjectAPI;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let handle = thread::spawn(move || {
        let (_stream, _) = listener.accept().unwrap();
        thread::sleep(Duration::from_millis(300));
    });
    let oss = OSS::new_with_opts(
        "key",
        "secret",
        &endpoint,
        "",
        Options {
            timeout: Some(Duration::from_millis(50)),
            ..Default::default()
        },
    );
    let err = oss
        .get_object("file", None::<HashMap<&str, &str>>, None)
        .unwrap_err();
    assert!(matches!(err, Error::Reqwest(ref e) if e.is_timeout()));
    handle.join().unwrap();
}

#[test]
fn v4_documented_canonical_request_hash() {
    // The published canonical hash is reproducible; the displayed signature uses a different/redacted secret.
    let canonical = "PUT\n/examplebucket/exampleobject\n\ncontent-disposition:attachment\ncontent-length:3\ncontent-md5:ICy5YqxZB1uWSwcVLSNLcA==\ncontent-type:text/plain\nx-oss-content-sha256:UNSIGNED-PAYLOAD\nx-oss-date:20250411T064124Z\n\ncontent-disposition;content-length\nUNSIGNED-PAYLOAD";
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(canonical.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash,
        "c46d96390bdbc2d739ac9363293ae9d710b14e48081fcb22cd8ad54b63136eca"
    );
}

#[test]
fn v4_canonicalization_signs_all_queries_and_required_headers() {
    let params = HashMap::from([
        ("prefix", Some("中 /+")),
        ("uploads", None),
        ("z", Some("")),
        ("中", Some("a")),
    ]);
    let query = crate::auth_v4::query(&params);
    assert_eq!(query, "%E4%B8%AD=a&prefix=%E4%B8%AD%20%2F%2B&uploads&z");
    let mut headers = HeaderMap::new();
    headers.insert("content-type", HeaderValue::from_static("text/plain"));
    headers.insert("x-oss-date", HeaderValue::from_static("20250411T064124Z"));
    headers.insert(
        "x-oss-content-sha256",
        HeaderValue::from_static("UNSIGNED-PAYLOAD"),
    );
    headers.insert("x-oss-security-token", HeaderValue::from_static("token"));
    headers.insert("authorization", HeaderValue::from_static("ignored"));
    assert_eq!(
        crate::auth_v4::canonical_request("POST", "bucket", "dir/中 +", &query, &headers).unwrap(),
        format!(
            "POST\n/bucket/dir/%E4%B8%AD%20%2B\n{query}\ncontent-type:text/plain\nx-oss-content-sha256:UNSIGNED-PAYLOAD\nx-oss-date:20250411T064124Z\nx-oss-security-token:token\n\n\nUNSIGNED-PAYLOAD"
        )
    );
    assert_eq!(
        crate::auth_v4::canonical_request("GET", "", "", "", &HeaderMap::new()).unwrap(),
        "GET\n/\n\n\n\nUNSIGNED-PAYLOAD"
    );
}

fn v4_client() -> OSS<'static> {
    OSS::new_v4(
        "key",
        "secret",
        "https://oss.example.com",
        "bucket",
        "cn-hangzhou",
    )
    .unwrap()
}

#[test]
fn constructors_keep_v1_and_v4_explicit() {
    assert!(client().region().is_none());
    assert_eq!(v4_client().region(), Some("cn-hangzhou"));
    for region in [
        "",
        " cn-hangzhou",
        "cn-hangzhou/oss",
        "CN-HANGZHOU",
        "cn-hangzhou\n",
    ] {
        assert!(OSS::new_v4("key", "secret", "oss.example.com", "bucket", region).is_err());
    }
    let (_, headers) = client()
        .build_request(RequestType::Get, "file", None::<HashMap<&str, &str>>, None)
        .unwrap();
    assert!(
        headers["authorization"]
            .to_str()
            .unwrap()
            .starts_with("OSS key:")
    );
    assert!(!headers.contains_key("x-oss-content-sha256"));
}

#[test]
fn v4_presign_fixed_fixture_and_expiration_validation() {
    let now = std::time::UNIX_EPOCH + Duration::from_secs(1_744_352_644); // 2025-04-11T06:24:04Z
    let oss = v4_client();
    let url = oss
        .presign_v4_at("dir/中 +", Duration::from_secs(60), now)
        .unwrap();
    assert_eq!(
        url,
        "https://bucket.oss.example.com/dir/%E4%B8%AD%20%2B?x-oss-credential=key%2F20250411%2Fcn-hangzhou%2Foss%2Faliyun_v4_request&x-oss-date=20250411T062404Z&x-oss-expires=60&x-oss-signature=9f69efeb4cfc60b2a32356c42b2df2f81febcfa48bcc8bff5b31fb30b592b7ab&x-oss-signature-version=OSS4-HMAC-SHA256"
    );
    for duration in [
        Duration::ZERO,
        Duration::from_secs(604_801),
        Duration::from_millis(1500),
    ] {
        assert!(oss.get_object_signed_url_v4("file", duration).is_err());
    }
    assert!(
        oss.get_object_signed_url_v4("file", Duration::from_secs(604_800))
            .is_ok()
    );
    assert!(
        client()
            .get_object_signed_url_v4("file", Duration::from_secs(60))
            .is_err()
    );
    let sts = oss.with_security_token("token+/=").unwrap();
    let url = sts
        .presign_v4_at("file", Duration::from_secs(43_200), now)
        .unwrap();
    assert!(url.contains("x-oss-security-token=token%2B%2F%3D"));
    assert!(
        sts.get_object_signed_url_v4("file", Duration::from_secs(43_201))
            .is_err()
    );
    assert!(!format!("{sts:?}").contains("token"));
}

#[test]
fn v4_copy_and_multipart_signatures_include_source_and_all_parameters() {
    let oss = v4_client().with_security_token("sts").unwrap();
    let resources = HashMap::from([("partNumber", Some("1")), ("uploadId", Some("+/="))]);
    let (url, headers) = oss
        .build_copy_request(
            "/source/file",
            "dest",
            None::<HashMap<&str, &str>>,
            resources.clone(),
        )
        .unwrap();
    assert!(url.ends_with("?partNumber=1&uploadId=%2B%2F%3D"));
    assert_eq!(headers["x-oss-security-token"], "sts");
    let timestamp = headers["x-oss-date"].to_str().unwrap();
    let canonical = crate::auth_v4::canonical_request(
        "PUT",
        "bucket",
        "dest",
        &crate::auth_v4::query(&resources),
        &headers,
    )
    .unwrap();
    let signature = crate::auth_v4::signature("secret", "cn-hangzhou", timestamp, &canonical);
    assert!(
        headers["authorization"]
            .to_str()
            .unwrap()
            .ends_with(&signature)
    );
    let mut changed = headers.clone();
    changed.insert("x-oss-copy-source", HeaderValue::from_static("/other/file"));
    let canonical = crate::auth_v4::canonical_request(
        "PUT",
        "bucket",
        "dest",
        &crate::auth_v4::query(&resources),
        &changed,
    )
    .unwrap();
    assert_ne!(
        signature,
        crate::auth_v4::signature("secret", "cn-hangzhou", timestamp, &canonical)
    );
}

#[test]
fn blocking_v4_requests_reach_transport() {
    use crate::{object::ObjectAPI, service::ServiceAPI};
    let (endpoint, handle) = server("200 OK", "", "data");
    let oss = OSS::new_v4("key", "secret", &endpoint, "", "cn-hangzhou").unwrap();
    assert_eq!(
        oss.get_object("file", None::<HashMap<&str, &str>>, None)
            .unwrap(),
        b"data"
    );
    let request = handle.join().unwrap();
    assert!(request.contains("authorization: OSS4-HMAC-SHA256 Credential=key/"));
    assert!(request.contains("x-oss-content-sha256: UNSIGNED-PAYLOAD"));

    let (endpoint, handle) = server(
        "200 OK",
        "",
        "<ListAllMyBucketsResult><Owner><ID>id</ID><DisplayName>name</DisplayName></Owner><Buckets/></ListAllMyBucketsResult>",
    );
    let oss = OSS::new_v4("key", "secret", &endpoint, "", "cn-hangzhou").unwrap();
    assert!(
        oss.list_bucket(None::<HashMap<&str, Option<&str>>>)
            .unwrap()
            .buckets()
            .is_empty()
    );
    assert!(
        handle
            .join()
            .unwrap()
            .contains("authorization: OSS4-HMAC-SHA256")
    );
}

#[tokio::test]
async fn async_v4_multipart_and_copy_reach_transport() {
    use crate::async_object::AsyncObjectAPI;
    for (method, body, operation) in [
        (
            "POST",
            "<InitiateMultipartUploadResult><Bucket>b</Bucket><Key>file</Key><UploadId>upload</UploadId></InitiateMultipartUploadResult>",
            0,
        ),
        ("PUT", "", 1),
        (
            "POST",
            "<CompleteMultipartUploadResult><Location>url</Location><Bucket>b</Bucket><Key>file</Key><ETag>etag</ETag></CompleteMultipartUploadResult>",
            2,
        ),
        ("DELETE", "", 3),
        ("PUT", "", 4),
    ] {
        let (endpoint, handle) = server("200 OK", "ETag: etag\r\n", body);
        let oss = OSS::new_v4("key", "secret", &endpoint, "", "cn-hangzhou").unwrap();
        let params = HashMap::from([("uploadId", Some("upload"))]);
        match operation {
            0 => {
                oss.init_multi("file", None, HashMap::from([("uploads", None::<&str>)]))
                    .await
                    .unwrap();
            }
            1 => {
                oss.upload_part(
                    b"",
                    "file",
                    None,
                    HashMap::from([("uploadId", Some("upload")), ("partNumber", Some("1"))]),
                )
                .await
                .unwrap();
            }
            2 => {
                oss.complete_multi(String::new(), "file", None, params)
                    .await
                    .unwrap();
            }
            3 => {
                oss.abort_multi("file", None, params).await.unwrap();
            }
            _ => {
                oss.copy_object_from_object(
                    "/bucket/source",
                    "file",
                    None::<HashMap<&str, &str>>,
                    None,
                )
                .await
                .unwrap();
            }
        }
        let request = handle.join().unwrap();
        assert!(request.starts_with(method));
        assert!(request.contains("authorization: OSS4-HMAC-SHA256"));
        if operation == 4 {
            assert!(request.contains("x-oss-copy-source: /bucket/source"));
        }
    }
}

#[tokio::test]
async fn v4_forbidden_response_does_not_retry_as_v1() {
    use crate::async_object::AsyncObjectAPI;
    let (endpoint, handle) = server("403 Forbidden", "", "<Error/>");
    let oss = OSS::new_v4("key", "secret", &endpoint, "", "cn-hangzhou").unwrap();
    assert!(matches!(
        oss.get_object("file", None::<HashMap<&str, &str>>, None)
            .await,
        Err(Error::Object(ObjectError::GetError { .. }))
    ));
    assert!(
        handle
            .join()
            .unwrap()
            .contains("authorization: OSS4-HMAC-SHA256")
    );
}

#[test]
fn v4_header_signature_matches_official_python_sdk() {
    // Generated using aliyun/aliyun-oss-python-sdk ProviderAuthV4 at fixed UTC time.
    let headers = HeaderMap::from_iter([
        (
            reqwest::header::CONTENT_TYPE,
            HeaderValue::from_static("text/plain"),
        ),
        (
            reqwest::header::HeaderName::from_static("x-oss-copy-source"),
            HeaderValue::from_static("/source/file"),
        ),
        (
            reqwest::header::HeaderName::from_static("x-oss-date"),
            HeaderValue::from_static("20250411T062404Z"),
        ),
        (
            reqwest::header::HeaderName::from_static("x-oss-content-sha256"),
            HeaderValue::from_static("UNSIGNED-PAYLOAD"),
        ),
    ]);
    let canonical = crate::auth_v4::canonical_request(
        "PUT",
        "bucket",
        "dir/中 +",
        "partNumber=1&uploadId=%2B%2F%3D",
        &headers,
    )
    .unwrap();
    assert_eq!(
        crate::auth_v4::signature("secret", "cn-hangzhou", "20250411T062404Z", &canonical),
        "45676eb22d4ec6803b602af540ccb8477d3676398962db41b61170daa2f66766"
    );
}

#[test]
fn legacy_presign_remains_v1_and_signs_sts_token() {
    use crate::object::ObjectAPI;
    let v1 = client().get_object_signed_url("file", 123);
    assert_eq!(v1, v4_client().get_object_signed_url("file", 123));
    assert!(!v1.contains("x-oss-signature-version"));
    let sts = client().with_security_token("token+/=").unwrap();
    let url = sts.get_object_signed_url("file", 123);
    assert!(url.ends_with("&security-token=token%2B%2F%3D"));
    let mut headers = HeaderMap::new();
    headers.insert("date", HeaderValue::from_static("123"));
    let signature = sts.sign(
        "GET",
        "secret",
        "bucket",
        "file",
        "security-token=token+/=",
        &headers,
    );
    assert!(url.contains(&format!("Signature={}", urlencoding::encode(&signature))));
}
