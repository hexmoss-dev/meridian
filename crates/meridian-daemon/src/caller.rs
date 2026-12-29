use zbus::{Connection, fdo, message::Header};

pub(crate) async fn require_unsandboxed(
    connection: &Connection,
    header: &Header<'_>,
) -> fdo::Result<()> {
    let pid = meridian_loop::bus::caller_pid(connection, header).await?;
    let sandboxed = meridian_loop::off_thread(move || meridian_desktop::access::sandboxed(pid))
        .await
        .unwrap_or(true);
    if sandboxed {
        return Err(fdo::Error::AccessDenied(
            "sandboxed callers are not permitted".to_owned(),
        ));
    }
    Ok(())
}
