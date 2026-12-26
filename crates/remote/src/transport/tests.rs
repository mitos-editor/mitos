use super::*;
use tempfile::tempdir;

#[tokio::test]
async fn names_are_exclusive_and_reusable_after_shutdown() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("remote");
    for name in ["", ".", "..", "a/b", r"a\b", "work:1", &"x".repeat(33)] {
        assert!(Listener::bind(&path, name).is_err());
    }
    assert!(!path.exists());
    let listener = Listener::bind(&path, "project-1")?;
    assert!(Listener::bind(&path, "project-1").is_err());
    drop(listener);
    let listener = Listener::bind(&path, "project-1")?;
    let server = tokio::spawn(listener.serve(|request| async move {
        match request {
            Request::Buffers {} => Ok(Response::Buffers(vec![])),
            _ => bail!("not available"),
        }
    }));
    assert!(matches!(
        call(&path, "project-1", &Request::Buffers {}).await?,
        Response::Buffers(buffers) if buffers.is_empty()
    ));
    let error = call(&path, "project-1", &Request::Diagnostics {})
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "not available");
    server.abort();
    let _ = server.await;
    assert!(!endpoint(&path, "project-1")?.exists());
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn reject_public_directories() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempdir()?;
    let path = dir.path();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
    assert!(Listener::bind(path, "work").is_err());
    Ok(())
}

#[tokio::test]
async fn preserve_unrelated_files() -> Result<()> {
    let dir = tempdir()?;
    let path = &dir.path().join("remote");
    drop(Listener::bind(path, "work")?);
    let file = endpoint(path, "work")?;
    fs::write(&file, "existing file")?;
    assert!(Listener::bind(path, "work").is_err());
    assert_eq!(fs::read_to_string(file)?, "existing file");
    Ok(())
}

#[tokio::test]
async fn malformed_or_oversized_requests_never_reach_the_handler() -> Result<()> {
    for input in [
        br#"{"method":"execute"}"#.to_vec(),
        br#"{"method":"open","path":"a","line":0}"#.to_vec(),
        br#"{"method":"selection","unknown":true}"#.to_vec(),
        vec![b' '; MAX_REQUEST_BYTES],
    ] {
        let (mut client, server) = tokio::io::duplex(MAX_REQUEST_BYTES + 1);
        write(&mut client, input).await?;
        serve_one(server, |_| async { panic!("unexpected editor request") }).await?;
        assert!(matches!(
            read::<Response>(&mut client, MAX_REPLY_BYTES).await?,
            Response::Error(_)
        ));
    }
    Ok(())
}

#[tokio::test]
async fn a_disconnected_client_cancels_pending_work() -> Result<()> {
    let (mut client, server) = tokio::io::duplex(128);
    write(&mut client, br#"{"method":"buffers"}"#.to_vec()).await?;
    let (started, ready) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(serve_one(server, |_| async move {
        started.send(()).unwrap();
        std::future::pending().await
    }));
    ready.await?;
    drop(client);
    timeout(Duration::from_secs(2), task).await???;
    Ok(())
}
