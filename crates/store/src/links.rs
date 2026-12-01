use database::{Conn, args};
use domain::workflow::ItemId;

use crate::{Error, Result};

#[derive(Debug, Clone, Copy)]
pub struct LinkOf<'a> {
    pub workflow: &'a str,
    pub member: &'a ItemId,
}

pub(crate) fn hold(conn: &mut dyn Conn, item: &ItemId, link: &LinkOf<'_>) -> Result<()> {
    let known: Option<String> = conn.one(
        "SELECT item FROM item_links WHERE workflow = ?1 AND member = ?2",
        args![link.workflow, link.member.as_str()],
    )?;
    if let Some(known) = known.map(ItemId::from).filter(|known| known != item) {
        let live = crate::log::current(conn, &known)?
            .is_some_and(|peer| !peer.is_cancelled() && peer.links.contains(link.member));
        if live {
            return Err(Error::Linked { member: link.member.to_string(), item: known.to_string() });
        }
    }
    conn.execute(
        "INSERT INTO item_links (workflow, member, item) VALUES (?1, ?2, ?3)
         ON CONFLICT (workflow, member) DO UPDATE SET item = excluded.item",
        args![link.workflow, link.member.as_str(), item.as_str()],
    )?;
    Ok(())
}
