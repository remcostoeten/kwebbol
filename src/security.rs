use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::path::Path;
use std::sync::{Mutex, OnceLock, PoisonError};

use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use rusqlite::{Connection, params};
use sha2::Sha256;

const APP_NAME: &str = "Kwebbol";
const FORMER_NAME: &str = "Kwebbel";
const MEDIA_MAGIC: &[u8; 8] = b"KWEBENC1";
const SQLITE_MAGIC: &[u8; 16] = b"SQLite format 3\0";
static DATA_KEY: OnceLock<[u8; 32]> = OnceLock::new();
static KEY_LOADING: Mutex<()> = Mutex::new(());

/**
 * @name data_key
 * @description Reads the key for local data from the system keyring, creating it on first use.
 *
 * @example
 * let key = data_key()?;
 */
pub fn data_key() -> io::Result<[u8; 32]> {
    if let Some(key) = DATA_KEY.get() {
        return Ok(*key);
    }
    let _loading = KEY_LOADING.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(key) = DATA_KEY.get() {
        return Ok(*key);
    }
    let key = load_data_key().map_err(|error| io::Error::new(io::ErrorKind::PermissionDenied, error))?;
    Ok(*DATA_KEY.get_or_init(|| key))
}

fn keyring_entry(app: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(app, "local-data-key").map_err(|error| format!("could not access the system keyring: {error}"))
}

fn read_secret(app: &str) -> Result<Option<Vec<u8>>, String> {
    match keyring_entry(app)?.get_secret() {
        Ok(secret) => Ok(Some(secret)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => Err(format!("could not read the system keyring: {error}")),
    }
}

/**
 * @name stored_key
 * @description Reads the key for local data, also under the app's former name, without creating one.
 *
 * @example
 * let key = stored_key()?;
 */
pub(crate) fn stored_key() -> Result<Option<[u8; 32]>, String> {
    let secret = match read_secret(APP_NAME)? {
        Some(secret) => Some(secret),
        None => read_secret(FORMER_NAME)?,
    };
    secret
        .map(|secret| {
            <[u8; 32]>::try_from(secret).map_err(|_| "the stored database key has an invalid length".to_string())
        })
        .transpose()
}

fn load_data_key() -> Result<[u8; 32], String> {
    let entry = keyring_entry(APP_NAME)?;
    let store = |secret: &[u8]| {
        entry
            .set_secret(secret)
            .map_err(|error| format!("could not store the database key: {error}"))
    };
    match stored_key()? {
        Some(secret) => {
            if read_secret(APP_NAME)?.is_none() {
                store(&secret)?;
            }
            Ok(secret)
        }
        None => {
            let dir = crate::db::data_dir();
            if has_encrypted_database(&dir).map_err(|error| error.to_string())? {
                return Err("the key for your local messages is missing from the system keyring".to_string());
            }
            let mut secret = [0; 32];
            getrandom::fill(&mut secret).map_err(|error| error.to_string())?;
            store(&secret)?;
            Ok(secret)
        }
    }
}

/**
 * @name claim_database
 * @description Opens a database that no other window is using and keeps others out until it is dropped.
 *
 * @example
 * let claimed = claim_database(&path, Some(&key))?;
 */
pub(crate) fn claim_database(path: &Path, key: Option<&[u8; 32]>) -> io::Result<Connection> {
    let database = if is_plaintext_database(path)? {
        Connection::open(path).map_err(database_io_error)?
    } else {
        let key = key.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the key for your local messages is missing from the system keyring",
            )
        })?;
        keyed_connection(path, key).map_err(database_io_error)?
    };
    claim_exclusively(&database)?;
    Ok(database)
}

fn has_encrypted_database(dir: &Path) -> io::Result<bool> {
    for name in ["messages.db", "session.db"] {
        let path = dir.join(name);
        if path.exists() && fs::metadata(&path)?.len() > 0 && !is_plaintext_database(&path)? {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn sqlcipher_key(key: &[u8; 32]) -> String {
    let hex = key.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    format!("x'{hex}'")
}

/**
 * @name protect_database
 * @description Creates a private encrypted database, or encrypts an existing plain one without losing rows.
 *
 * @example
 * protect_database(&path, &data_key()?)?;
 */
pub fn protect_database(path: &Path, key: &[u8; 32]) -> io::Result<()> {
    open_protected(path, key).map(drop)
}

/**
 * @name open_protected
 * @description Does the same as protect_database and returns the connection it checked the key with.
 *
 * @example
 * let db = open_protected(&path, &data_key()?)?;
 */
pub fn open_protected(path: &Path, key: &[u8; 32]) -> io::Result<Connection> {
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
        set_private_permissions(parent, true)?;
    }
    recover_database_backup(path)?;
    if !path.exists() {
        let mut options = OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(path)?;
    }
    if fs::metadata(path)?.len() > 0 && is_plaintext_database(path)? {
        migrate_plaintext_database(path, key)?;
    }
    let connection = keyed_connection(path, key)
        .map_err(invalid_database_key)
        .map_err(database_io_error)?;
    secure_database_files(path)?;
    let leftover = side_path(path, ".plaintext.bak");
    if leftover.exists() {
        fs::remove_file(leftover)?;
    }
    Ok(connection)
}

/**
 * @name keyed_connection
 * @description Opens an encrypted database and checks that the key fits.
 *
 * @example
 * let db = keyed_connection(&path, &key)?;
 */
pub fn keyed_connection(path: &Path, key: &[u8; 32]) -> rusqlite::Result<Connection> {
    let connection = Connection::open(path)?;
    connection.execute_batch(&format!("PRAGMA key = \"{}\";", sqlcipher_key(key)))?;
    connection.query_row("SELECT count(*) FROM sqlite_master", [], |row| row.get::<_, i64>(0))?;
    Ok(connection)
}

fn is_plaintext_database(path: &Path) -> io::Result<bool> {
    let mut file = fs::File::open(path)?;
    let mut header = [0; SQLITE_MAGIC.len()];
    match file.read_exact(&mut header) {
        Ok(()) => Ok(&header == SQLITE_MAGIC),
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Ok(true),
        Err(error) => Err(error),
    }
}

fn migrate_plaintext_database(path: &Path, key: &[u8; 32]) -> io::Result<()> {
    let encrypted_path = side_path(path, ".encrypted.tmp");
    let backup_path = side_path(path, ".plaintext.bak");
    if encrypted_path.exists() {
        fs::remove_file(&encrypted_path)?;
    }
    let plaintext = Connection::open(path).map_err(database_io_error)?;
    claim_exclusively(&plaintext)?;
    let version: i64 = plaintext
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(database_io_error)?;
    plaintext
        .execute(
            "ATTACH DATABASE ?1 AS encrypted KEY ?2",
            params![encrypted_path.to_string_lossy(), sqlcipher_key(key)],
        )
        .map_err(database_io_error)?;
    plaintext
        .query_row("SELECT sqlcipher_export('encrypted')", [], |_| Ok(()))
        .map_err(database_io_error)?;
    plaintext
        .execute_batch(&format!(
            "PRAGMA encrypted.user_version = {version}; DETACH DATABASE encrypted;"
        ))
        .map_err(database_io_error)?;
    let encrypted = keyed_connection(&encrypted_path, key).map_err(database_io_error)?;
    if table_counts(&plaintext).map_err(database_io_error)? != table_counts(&encrypted).map_err(database_io_error)? {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the encrypted copy does not match the original database",
        ));
    }
    drop(encrypted);
    fs::File::open(&encrypted_path)?.sync_all()?;
    fs::rename(path, &backup_path)?;
    if let Err(error) = fs::rename(&encrypted_path, path) {
        let _ = fs::rename(&backup_path, path);
        return Err(error);
    }
    drop(plaintext);
    fs::remove_file(backup_path)?;
    secure_database_files(path)
}

fn claim_exclusively(database: &Connection) -> io::Result<()> {
    let in_use = || {
        io::Error::new(
            io::ErrorKind::ResourceBusy,
            "another window of this app is still using it, quit that one first",
        )
    };
    let mode: String = database
        .query_row("PRAGMA journal_mode = DELETE", [], |row| row.get(0))
        .map_err(|_| in_use())?;
    if mode != "delete" {
        return Err(in_use());
    }
    database
        .execute_batch("PRAGMA locking_mode = EXCLUSIVE; BEGIN EXCLUSIVE; COMMIT;")
        .map_err(|_| in_use())
}

fn table_counts(database: &Connection) -> rusqlite::Result<Vec<(String, i64)>> {
    let names = database
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    names
        .into_iter()
        .map(|name| {
            let quoted = name.replace('"', "\"\"");
            let count = database.query_row(&format!("SELECT count(*) FROM \"{quoted}\""), [], |row| row.get(0))?;
            Ok((name, count))
        })
        .collect()
}

fn recover_database_backup(path: &Path) -> io::Result<()> {
    let backup_path = side_path(path, ".plaintext.bak");
    if !path.exists() && backup_path.exists() {
        fs::rename(backup_path, path)?;
    }
    Ok(())
}

fn secure_database_files(path: &Path) -> io::Result<()> {
    set_private_permissions(path, false)?;
    for suffix in ["-wal", "-shm"] {
        let sidecar = side_path(path, suffix);
        if sidecar.exists() {
            set_private_permissions(&sidecar, false)?;
        }
    }
    Ok(())
}

fn set_private_permissions(path: &Path, directory: bool) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(
            path,
            fs::Permissions::from_mode(if directory { 0o700 } else { 0o600 }),
        )?;
    }
    #[cfg(not(unix))]
    let _ = (path, directory);
    Ok(())
}

fn side_path(path: &Path, suffix: &str) -> std::path::PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    name.into()
}

fn database_io_error(error: rusqlite::Error) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}

fn invalid_database_key(error: rusqlite::Error) -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_NOTADB),
        Some(format!("could not verify the encrypted database key: {error}")),
    )
}

/**
 * @name encrypt_media
 * @description Encrypts the bytes of a cached media file.
 *
 * @example
 * let sealed = encrypt_media(&bytes, &key)?;
 */
pub fn encrypt_media(data: &[u8], key: &[u8; 32]) -> io::Result<Vec<u8>> {
    let cipher = media_cipher(key)?;
    let mut nonce = [0; 24];
    getrandom::fill(&mut nonce).map_err(|error| io::Error::other(error.to_string()))?;
    let nonce = XNonce::from(nonce);
    let ciphertext = cipher
        .encrypt(&nonce, data)
        .map_err(|_| io::Error::other("could not encrypt cached media"))?;
    let mut output = Vec::with_capacity(MEDIA_MAGIC.len() + nonce.len() + ciphertext.len());
    output.extend_from_slice(MEDIA_MAGIC);
    output.extend_from_slice(&nonce);
    output.extend_from_slice(&ciphertext);
    Ok(output)
}

/**
 * @name decrypt_media
 * @description Decrypts a cached media file, passing files that were never encrypted through unchanged.
 *
 * @example
 * let bytes = decrypt_media(&sealed, &key)?;
 */
pub fn decrypt_media(data: &[u8], key: &[u8; 32]) -> io::Result<Vec<u8>> {
    if !data.starts_with(MEDIA_MAGIC) {
        return Ok(data.to_vec());
    }
    let nonce_start = MEDIA_MAGIC.len();
    let body_start = nonce_start + 24;
    let nonce: [u8; 24] = data
        .get(nonce_start..body_start)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "cached media is truncated"))?
        .try_into()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "cached media is truncated"))?;
    let nonce = XNonce::from(nonce);
    let ciphertext = data
        .get(body_start..)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "cached media is truncated"))?;
    media_cipher(key)?
        .decrypt(&nonce, ciphertext)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "cached media failed authentication"))
}

fn media_cipher(key: &[u8; 32]) -> io::Result<XChaCha20Poly1305> {
    let hkdf = Hkdf::<Sha256>::new(Some(b"kwebbel-media-v1"), key);
    let mut media_key = [0; 32];
    hkdf.expand(b"media-cache-key", &mut media_key)
        .map_err(|_| io::Error::other("could not derive the media encryption key"))?;
    Ok(XChaCha20Poly1305::new((&media_key).into()))
}

pub(crate) fn write_media_file(path: &Path, data: &[u8], key: &[u8; 32]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
        set_private_permissions(parent, true)?;
    }
    let encrypted = encrypt_media(data, key)?;
    let temp_path = side_path(path, ".tmp");
    fs::write(&temp_path, encrypted)?;
    set_private_permissions(&temp_path, false)?;
    fs::rename(temp_path, path)?;
    set_private_permissions(path, false)
}

pub(crate) fn secure_media_directory(path: &Path) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
        set_private_permissions(parent, true)?;
    }
    fs::create_dir_all(path)?;
    set_private_permissions(path, true)
}

/**
 * @name read_media_file
 * @description Reads and decrypts a cached media file.
 *
 * @example
 * let bytes = read_media_file(&path, &key)?;
 */
pub fn read_media_file(path: &Path, key: &[u8; 32]) -> io::Result<Vec<u8>> {
    decrypt_media(&fs::read(path)?, key)
}

pub(crate) fn migrate_media_file(path: &Path, key: &[u8; 32]) -> io::Result<()> {
    if is_encrypted_media(path)? {
        return Ok(());
    }
    write_media_file(path, &fs::read(path)?, key)
}

fn is_encrypted_media(path: &Path) -> io::Result<bool> {
    let mut header = [0; MEDIA_MAGIC.len()];
    match fs::File::open(path)?.read_exact(&mut header) {
        Ok(()) => Ok(&header == MEDIA_MAGIC),
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
        Err(error) => Err(error),
    }
}

/**
 * @name migrate_media_cache
 * @description Encrypts every plain file in a media folder and its subfolders.
 *
 * @example
 * migrate_media_cache(&media_dir(), &key)?;
 */
pub fn migrate_media_cache(path: &Path, key: &[u8; 32]) -> io::Result<()> {
    if !path.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let item_path = entry.path();
        if entry.file_type()?.is_dir() {
            migrate_media_cache(&item_path, key)?;
        } else if entry.file_type()?.is_file()
            && !item_path.extension().is_some_and(|extension| extension == "tmp")
        {
            migrate_media_file(&item_path, key)?;
        }
    }
    Ok(())
}
