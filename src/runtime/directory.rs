//! Session-scoped contact I/O. There is at most one outstanding picker
//! request. Dropping its future also discards any late reply.
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use botd_client::domain::{Address, ThreadId};
use botd_client::protocol::Role;
use botd_client::{Client, ContactError, Status, Subscription, SyncState, ThreadMirror};

use crate::Model;
use crate::contacts::{Entry, Intent, Opened, Selection};

type Follow = (ThreadId, Subscription<ThreadMirror>);
type Live = (Opened, Subscription<ThreadMirror>);
type Error = &'static str;

fn reason(error: ContactError) -> Error {
    match error {
        ContactError::Unsupported => "directory unsupported",
        ContactError::Forbidden => "no access",
        ContactError::Unbound => "untrusted route",
        ContactError::WrongDaemon => "wrong host",
        ContactError::Unavailable => "contact unavailable",
        ContactError::InvalidInventory => "invalid directory",
    }
}

async fn list(client: &Client) -> Result<Vec<Entry>, Error> {
    client.session_contacts(None).await.map_err(reason)
}

async fn exact(client: &Client, address: &Address) -> Result<Entry, Error> {
    client
        .session_contacts(Some(address))
        .await
        .map_err(reason)?
        .pop()
        .ok_or("contact unavailable")
}

fn check(status: &Status, address: &Address) -> Result<(), Error> {
    match status {
        Status::Connected { server, .. } if address.daemon_name().as_str() != server => {
            Err("wrong host")
        }
        Status::Connected {
            role: Role::Operator | Role::Observer,
            ..
        } if !address.is_daemon() => Ok(()),
        Status::Connected { .. } => Err("no access"),
        _ => Err("offline"),
    }
}

async fn open(client: &Client, intent: Intent) -> Result<Live, Error> {
    let mut changes = client.status();
    let status = changes.borrow_and_update().clone();
    let address = match &intent {
        Intent::Public(t) => t.address.clone(),
        Intent::Exact(a) => a.clone(),
    };
    check(&status, &address)?;
    if let Intent::Public(t) = &intent
        && (!matches!(&status,Status::Connected{log_id,..} if *log_id==t.log)
            || !list(client).await?.iter().any(|e| {
                e.id == t.bot
                    && e.name.as_str() == address.name()
                    && e.standing_thread == Some(t.thread)
            }))
    {
        return Err("contact changed · refresh");
    }
    let entry = exact(client, &address).await?;
    let thread = entry.standing_thread.ok_or("no standing thread")?;
    if let Intent::Public(t) = &intent
        && (t.bot != entry.id || t.thread != thread)
    {
        return Err("contact changed · refresh");
    }
    let (contact, mut sub) = match client.add_contact(address.clone()).await {
        Ok(c) if c.key.bot == entry.id && c.address == address => {
            let sub = client.subscribe_contact(&c).await.map_err(reason)?;
            (Some(c), sub)
        }
        Ok(_) => return Err("contact changed · refresh"),
        // A local administration socket has no durable TLS key. Never
        // downgrade an ambiguous or mixed network route to a local one.
        Err(ContactError::Unbound) if client.management_shell() => {
            (None, client.subscribe_thread(thread))
        }
        Err(e) => return Err(reason(e)),
    };
    {
        let view = sub
            .wait_for(|v| matches!(v.sync, SyncState::Live | SyncState::Failed(_)))
            .await
            .map_err(|_| "connection lost")?;
        if view.sync != SyncState::Live
            || view.mirror.as_ref().is_none_or(|m| m.stream.id() != thread)
            || changes.has_changed().unwrap_or(true)
        {
            return Err("contact unavailable");
        }
    }
    Ok((
        Opened {
            entry,
            address,
            thread,
            contact,
            status,
        },
        sub,
    ))
}

pub(super) async fn initial(client: &Client, name: String) -> Result<Live, Error> {
    let address = if name.contains('@') {
        name.parse().map_err(|_| "use bot@server")?
    } else {
        let Status::Connected { server, log_id, .. } = client.status().borrow().clone() else {
            return Err("offline");
        };
        let e = list(client)
            .await?
            .into_iter()
            .find(|e| e.name.as_str() == name)
            .ok_or("not listed · use bot@server")?;
        let address = format!("{name}@{server}")
            .parse()
            .map_err(|_| "invalid address")?;
        let target = crate::contacts::Target {
            host: server,
            log: log_id,
            bot: e.id,
            thread: e.standing_thread.ok_or("no standing thread")?,
            address,
        };
        return open(client, Intent::Public(target)).await;
    };
    open(client, Intent::Exact(address)).await
}

pub(super) async fn verify(
    client: &Client,
    opened: &Opened,
    thread: ThreadId,
) -> Result<(), Error> {
    let mut changes = client.status();
    if *changes.borrow_and_update() != opened.status
        || !matches!(
            opened.status,
            Status::Connected {
                role: Role::Operator,
                ..
            }
        )
        || thread != opened.thread
    {
        return Err("contact connection changed");
    }
    let current = if let Some(contact) = &opened.contact {
        client.contact_thread(contact).await.map_err(reason)?
    } else {
        let entry = exact(client, &opened.address).await?;
        if !client.management_shell() || entry.id != opened.entry.id {
            return Err("contact changed");
        }
        entry.standing_thread.ok_or("contact unavailable")?
    };
    if current != thread || changes.has_changed().unwrap_or(true) {
        return Err("contact changed");
    }
    Ok(())
}

pub(super) enum Reply {
    Rows(Result<Vec<Entry>, Error>),
    Conversation(Box<Result<Live, Error>>),
}
type Pending = Pin<Box<dyn Future<Output = Reply> + Send>>;

#[derive(Default)]
pub(super) struct Picker {
    task: Option<(Option<Selection>, Pending)>,
}

impl Picker {
    pub fn sync(&mut self, client: &Client, model: &Model, status: &Status) {
        let directory = &model.directory;
        if !model.in_contacts()
            || !matches!(status, Status::Connected { .. })
            || (directory.intent.is_none() && directory.rows.is_some() && !directory.refresh)
        {
            self.task = None;
            return;
        }
        if self
            .task
            .as_ref()
            .is_some_and(|(key, _)| key == &directory.intent)
        {
            return;
        }
        let client = client.clone();
        let intent = directory.intent.clone();
        self.task = Some((
            intent.clone(),
            Box::pin(async move {
                match intent {
                    Some(intent) => Reply::Conversation(Box::new(
                        tokio::time::timeout(Duration::from_secs(15), open(&client, intent.target))
                            .await
                            .unwrap_or(Err("lookup timed out")),
                    )),
                    None => Reply::Rows(list(&client).await),
                }
            }),
        ));
    }

    pub async fn next(&mut self) -> Reply {
        match &mut self.task {
            None => std::future::pending().await,
            Some((_, task)) => task.await,
        }
    }

    pub fn accept(&mut self, model: &mut Model, followed: &mut Option<Follow>, reply: Reply) {
        self.task = None;
        let write = model.directory.intent.take().is_some_and(|s| s.write);
        model.directory.refresh = false;
        match reply {
            Reply::Rows(rows) => model.directory.rows = Some(rows),
            Reply::Conversation(result) => match *result {
                Ok((opened, sub)) => {
                    let ready = {
                        let view = sub.view();
                        view.sync == SyncState::Live
                            && view
                                .mirror
                                .as_ref()
                                .and_then(|m| m.stream.thread())
                                .is_some_and(|t| crate::transcript::open_request(t).is_none())
                    };
                    if write && ready && crate::contacts::operator(&opened.status) {
                        crate::update::chat(model, opened.thread);
                    } else {
                        model.overlay = None;
                        crate::update::open(model, crate::view::Pick::Thread(opened.thread));
                    }
                    *followed = Some((opened.thread, sub));
                    model.directory.opened = Some(opened);
                    model.directory.rows = None;
                    model.notice = None;
                }
                Err(reason) => {
                    model.directory.problem = Some(reason);
                    model.directory.rows = None;
                }
            },
        }
    }

    pub fn reset(&mut self, model: &mut Model) {
        self.task = None;
        if model.directory.opened.take().is_some() {
            model.screen = crate::Screen::Empty;
            model.overlay = Some(crate::Overlay::Picker(crate::Picker {
                list: crate::List::Contacts,
                ..Default::default()
            }));
            model.notice = Some("connection changed · reopen contact".into());
        }
        model.directory = crate::contacts::Directory::default();
        model.seen_contacts.clear();
    }
}
