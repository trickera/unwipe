//! Each backup has its own key, and that key is locked by the user's password (age format).
//! Without the password there is no way in, not even for whoever wrote the app.
use crate::fail;
use age::secrecy::{ExposeSecret, SecretString};
use age::pq::Identity;
use std::io::{Error, Read, Result, Write};

pub const MIN_PASSWORD: usize = 10;

pub struct Key(Identity);

impl Key {
    pub fn new() -> Self {
        Self(Identity::generate())
    }

    pub fn lock_key(&self, password: &str) -> Result<Vec<u8>> {
        let mut v = vec![];
        let mut w = age::Encryptor::with_user_passphrase(SecretString::from(password.to_owned())).wrap_output(&mut v)?;
        w.write_all(self.0.to_string().expose_secret().as_bytes())?;
        w.finish()?;
        Ok(v)
    }

    pub fn open(locked: &[u8], password: &str) -> Result<Self> {
        let d = age::Decryptor::new(locked).map_err(|_| fail("the key file is damaged"))?;
        let id = age::scrypt::Identity::new(SecretString::from(password.to_owned()));
        let mut s = String::new();
        d.decrypt(std::iter::once(&id as &dyn age::Identity)).map_err(|_| fail("wrong password"))?.read_to_string(&mut s)?;
        s.parse().map(Self).map_err(|_| fail("the key file is damaged"))
    }

    pub fn seal<W: Write>(&self, w: W) -> Result<age::stream::StreamWriter<W>> {
        let r = self.0.to_public();
        age::Encryptor::with_recipients(std::iter::once(&r as &dyn age::Recipient)).map_err(Error::other)?.wrap_output(w)
    }

    pub fn unseal<R: Read>(&self, r: R) -> Result<impl Read + use<R>> {
        age::Decryptor::new(r).map_err(Error::other)?.decrypt(std::iter::once(&self.0 as &dyn age::Identity)).map_err(Error::other)
    }
}
