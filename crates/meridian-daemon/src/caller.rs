use zbus::{
    Connection,
    fdo::{self, DBusProxy},
    message::Header,
    names::{BusName, UniqueName},
    proxy::CacheProperties,
};

pub(crate) async fn require_unsandboxed(
    connection: &Connection,
    header: &Header<'_>,
) -> fdo::Result<()> {
    let sender = header
        .sender()
        .map(UniqueName::as_str)
        .filter(|sender| !sender.is_empty())
        .ok_or_else(|| fdo::Error::AccessDenied("missing bus sender".to_owned()))?;
    let name = BusName::try_from(sender)
        .map_err(|error| fdo::Error::AccessDenied(format!("invalid bus sender: {error}")))?;
    let dbus = DBusProxy::builder(connection)
        .cache_properties(CacheProperties::No)
        .build()
        .await
        .map_err(|error| fdo::Error::AccessDenied(format!("cannot verify caller: {error}")))?;
    let pid = dbus
        .get_connection_unix_process_id(name)
        .await
        .map_err(|error| fdo::Error::AccessDenied(format!("cannot identify caller: {error}")))?;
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
