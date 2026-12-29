use super::{hex, Account, Key, Login};
use anyhow::{ensure, Result};
use dtnext_store::AuxStore;
use std::path::Path;
use subtle::ConstantTimeEq;

const PEPPER_MARKER: &str = "account/pepper/v1";

pub(super) struct AccountStore(AuxStore);

fn uid_key(uid: &str) -> String {
    format!("account/uid/{uid}")
}

fn phone_key(phone: Key) -> String {
    format!("phone/{}", hex(&phone))
}

fn guest_key(device: Key) -> String {
    format!("guest/{}", hex(&device))
}

impl AccountStore {
    pub(super) fn open(path: &Path, marker: &[u8]) -> Result<Self> {
        let db = AuxStore::open(path, 8 * 1024 * 1024)?;
        match db.aux_get(PEPPER_MARKER)? {
            Some(previous) => ensure!(
                bool::from(previous.as_slice().ct_eq(marker)),
                "account pepper does not match database"
            ),
            None => db.aux_set_durable(PEPPER_MARKER, marker)?,
        }
        Ok(Self(db))
    }

    pub(super) fn by_phone(&self, phone: Key) -> Result<Option<Account>> {
        let Some(uid) = self.0.aux_get(&phone_key(phone))? else {
            return Ok(None);
        };
        self.by_uid(std::str::from_utf8(&uid)?)
    }

    pub(super) fn by_device(&self, device: Key) -> Result<Option<Account>> {
        let Some(uid) = self.0.aux_get(&guest_key(device))? else {
            return Ok(None);
        };
        let account = self.by_uid(std::str::from_utf8(&uid)?)?
            .ok_or_else(|| anyhow::anyhow!("guest account missing"))?;
        ensure!(matches!(&account.login, Login::Guest { device: key } if key == &device),
            "inconsistent guest account index");
        Ok(Some(account))
    }

    pub(super) fn by_uid(&self, uid: &str) -> Result<Option<Account>> {
        self.0
            .aux_get(&uid_key(uid))?
            .map(|raw| dtnext_json::from_slice(&raw).map_err(Into::into))
            .transpose()
    }

    pub(super) fn save(&self, account: &Account) -> Result<()> {
        self.0
            .aux_set_durable(&uid_key(&account.uid), &serde_json::to_vec(account)?)
    }

    pub(super) fn insert(&self, account: &Account) -> Result<()> {
        let index = match &account.login {
            Login::Phone(login) => phone_key(login.phone),
            Login::Guest { device } => guest_key(*device),
        };
        self.save_indexed(account, index, &[])
    }

    pub(super) fn change_phone(&self, account: &Account, old: Key) -> Result<()> {
        self.save_indexed(account, phone_key(account.phone_login()?.phone), &[phone_key(old)])
    }

    pub(super) fn bind_identity(&self, account: &Account, identity: Key) -> Result<()> {
        let index = format!("identity/{}", hex(&identity));
        ensure!(self.0.aux_get(&index)?.is_none(), "identity has already been bound");
        self.save_indexed(account, index, &[])
    }

    fn save_indexed(&self, account: &Account, index: String, remove: &[String]) -> Result<()> {
        self.0.aux_apply_durable(
            &[
                (uid_key(&account.uid), serde_json::to_vec(account)?),
                (index, account.uid.as_bytes().to_vec()),
            ],
            remove,
        )
    }
}
