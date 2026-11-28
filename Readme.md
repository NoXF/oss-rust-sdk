# OSS-Rust-SDK

[![Latest Version](https://img.shields.io/crates/v/oss-rust-sdk.svg)](https://crates.io/crates/oss-rust-sdk)

An unofficial Aliyun OSS SDK with blocking and async object, bucket-listing, and async multipart APIs.

## Toolchain and dependencies

Development uses the current stable Rust toolchain (`rust-toolchain.toml`), verified with Rust 1.100.1. The crate requires Rust 1.100 or later and uses edition 2024. The example is a workspace member; `Cargo.lock` is checked in for reproducible development and CI builds.

The default `native-tls` feature uses the platform TLS implementation. To use rustls:

```toml
[dependencies]
oss-rust-sdk = { version = "0.11", default-features = false, features = ["rustls-tls"] }
```

Without either TLS feature, only HTTP endpoints are supported. Endpoints without a scheme now default to HTTPS. Pass an explicit `http://` endpoint when HTTP is intended. Supply a regional endpoint without the bucket prefix, for example `https://oss-cn-hangzhou.aliyuncs.com`.

## Signature compatibility

The SDK supports **V1 and V4**. Existing `OSS::new` and `OSS::new_with_opts` calls keep V1 behavior. To opt into V4, use `OSS::new_v4` or `OSS::new_v4_with_opts` and specify the bucket region explicitly. There is no automatic fallback to V1 after an authentication error.

```rust,no_run
use oss_rust_sdk::{oss::OSS, async_object::AsyncObjectAPI};
use std::{collections::HashMap, time::Duration};

#[tokio::main]
async fn main() -> Result<(), oss_rust_sdk::errors::Error> {
    let oss = OSS::new_v4(
        "access-key-id", "access-key-secret",
        "https://oss-cn-hangzhou.aliyuncs.com", "bucket", "cn-hangzhou",
    )?;
    // With temporary credentials, attach the STS token:
    // let oss = oss.with_security_token("security-token")?;
    let data = oss.get_object("dir/file.txt", None::<HashMap<&str, &str>>, None).await?;
    let url = oss.get_object_signed_url_v4("dir/file.txt", Duration::from_secs(3600))?;
    Ok(())
}
```

V4 applies to the existing blocking and async object, copy, list, and multipart request APIs. `set_bucket` on a V4 client is only appropriate for another bucket in the same region; create a new client for a different region. Region values are syntax-checked, but the SDK cannot verify the actual bucket region without contacting OSS. The existing endpoint format remains a regional endpoint without the bucket prefix; custom CNAME addressing and OSS CloudBox are not implemented.

The new `get_object_signed_url_v4` generates GET URLs, requires a V4 client, and returns `Result<String, Error>`. Its `Duration` must be whole seconds in 1–604800 (7 days), or 1–43200 (12 hours) with an STS token. Temporary credentials may expire sooner; tokens are not automatically refreshed. **The old `ObjectAPI::get_object_signed_url` remains explicitly V1, even when called on a V4 client**, and still takes an absolute Unix timestamp. Migrate URL-generation calls to the new method when switching to V4.

Alibaba Cloud has phased out V1 for new users and buckets. Retain V1 only for existing workloads that still accept it. See the [official migration guide](https://www.alibabacloud.com/help/en/oss/developer-reference/guidelines-for-upgrading-v1-signatures-to-v4-signatures) and [V4 URL rules](https://www.alibabacloud.com/help/en/oss/developer-reference/add-signatures-to-urls). Existing bucket contents do not need migration.

## Blocking API

Import only the blocking traits in blocking code. Do not call blocking methods from inside a Tokio async runtime; use the async API there.

```rust,no_run
use oss_rust_sdk::prelude::*;
use std::collections::HashMap;

fn main() -> Result<(), oss_rust_sdk::errors::Error> {
    let oss = OSS::new("access-key-id", "access-key-secret", "https://oss-cn-hangzhou.aliyuncs.com", "bucket");
    let buckets = oss.list_bucket(None::<HashMap<&str, Option<&str>>>)?;
    for bucket in buckets.buckets() {
        println!("{}", bucket.name());
    }

    let body = oss.get_object("dir/file.txt", None::<HashMap<&str, &str>>, None)?;
    oss.put_object_from_buffer(&body, "dir/copy.txt", None::<HashMap<&str, &str>>, None)?;
    oss.put_object_from_file("local.txt", "dir/upload.txt", None::<HashMap<&str, &str>>, None)?;
    // Copy sources include the source bucket and key.
    oss.copy_object_from_object("/bucket/dir/file.txt", "dir/server-copy.txt", None::<HashMap<&str, &str>>, None)?;
    oss.delete_object("dir/copy.txt")?;
    Ok(())
}
```

Object names and query parameters are supplied as raw text and encoded by the SDK. Copy-source headers must already contain a URL-encoded source path. `get_object_signed_url` accepts an absolute Unix expiration timestamp in seconds, not a duration.

## Async API

```rust,no_run
use oss_rust_sdk::{async_object::AsyncObjectAPI, oss::OSS};
use std::collections::HashMap;

#[tokio::main]
async fn main() -> Result<(), oss_rust_sdk::errors::Error> {
    let oss = OSS::new("access-key-id", "access-key-secret", "https://oss-cn-hangzhou.aliyuncs.com", "bucket");
    let body = oss.get_object("dir/file.txt", None::<HashMap<&str, &str>>, None).await?;
    oss.put_object(&body, "dir/copy.txt", None::<HashMap<&str, &str>>, None).await?;
    let objects = oss.list_object(None, HashMap::from([("prefix", Some("dir/"))])).await?;
    for object in objects.contents() {
        println!("{}", object.key());
    }
    Ok(())
}
```

Use `oss_rust_sdk::async_service::ServiceAPI` for async bucket listing. `OSS::new_with_opts` accepts a timeout and connection-pool settings; timeout settings apply to both blocking and async requests. Blocking requests currently create a client per call, so pool reuse is limited to the async client. Automatic redirects are disabled for signed requests. `set_bucket` changes the target bucket.

## Development

```sh
cargo test --workspace --locked
cargo test -p oss-rust-sdk --no-default-features --features rustls-tls --locked
cargo check -p oss-rust-sdk --no-default-features --locked
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo fmt --all -- --check
```

Tests use fixed signature fixtures, XML fixtures, and a local HTTP server. They do not require cloud credentials and do not modify remote OSS data. Real OSS integration and TLS handshakes against OSS still need a configured account and bucket.

## License

Apache License 2.0.
