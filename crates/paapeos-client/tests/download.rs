//! A file is written as it arrives, and one that was cut is never complete.

use paapeos_client::{Client, ClientConfig, ClientError};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// A client of a server that gives `answer`, byte for byte, to one request.
async fn against(answer: &'static str) -> Client {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            request.push(stream.read_u8().await.unwrap());
        }
        stream.write_all(answer.as_bytes()).await.unwrap();
        stream.shutdown().await.unwrap();
    });
    Client::new(ClientConfig::new(&format!("http://{address}/")).unwrap()).unwrap()
}

#[tokio::test]
async fn a_whole_file_is_written_and_counted() {
    let client = against("HTTP/1.1 200 OK\r\ncontent-length: 5\r\n\r\nhello").await;
    let mut out = Vec::new();
    assert_eq!(client.download("api/v1/file", &mut out).await.unwrap(), 5);
    assert_eq!(out, b"hello");
}

#[tokio::test]
async fn a_cut_file_is_an_error() {
    let client = against("HTTP/1.1 200 OK\r\ncontent-length: 9\r\n\r\nhello").await;
    let mut out = Vec::new();
    assert!(client.download("api/v1/file", &mut out).await.is_err());
}

#[tokio::test]
async fn a_refusal_writes_nothing() {
    let client = against("HTTP/1.1 404 Not Found\r\ncontent-length: 4\r\n\r\nnone").await;
    let mut out = Vec::new();
    let error = client.download("api/v1/file", &mut out).await.unwrap_err();
    assert!(matches!(error, ClientError::NotFound(_)), "{error}");
    assert!(out.is_empty());
}
