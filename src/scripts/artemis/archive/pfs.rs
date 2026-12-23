//! Artemis Engine PFS Archive (pf6 and pf8)
use super::detect_script_type;
use crate::ext::io::*;
use crate::scripts::base::*;
use crate::types::*;
use crate::utils::struct_pack::*;
use anyhow::Result;
use digest_io::IoWrapper;
use msg_tool_macro::*;
use sha1::Digest;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::{Arc, Mutex};

#[derive(Debug)]
/// The builder for Artemis PFS archive scripts.
pub struct ArtemisArcBuilder {}

impl ArtemisArcBuilder {
    /// Creates a new instance of `ArtemisArcBuilder`.
    pub fn new() -> Self {
        ArtemisArcBuilder {}
    }
}

impl ScriptBuilder for ArtemisArcBuilder {
    fn default_encoding(&self) -> Encoding {
        Encoding::Utf8
    }

    fn default_archive_encoding(&self) -> Option<Encoding> {
        Some(Encoding::Utf8)
    }

    fn build_script(
        &self,
        buf: Vec<u8>,
        filename: &str,
        _encoding: Encoding,
        archive_encoding: Encoding,
        config: &ExtraConfig,
        _archive: Option<&Box<dyn Script>>,
    ) -> Result<Box<dyn Script + Send + Sync>> {
        Ok(Box::new(ArtemisArc::new(
            MemReader::new(buf),
            archive_encoding,
            config,
            filename,
        )?))
    }

    fn build_script_from_file(
        &self,
        filename: &str,
        _encoding: Encoding,
        archive_encoding: Encoding,
        config: &ExtraConfig,
        _archive: Option<&Box<dyn Script>>,
    ) -> Result<Box<dyn Script + Send + Sync>> {
        let f = std::fs::File::open(filename)?;
        let f = std::io::BufReader::new(f);
        Ok(Box::new(ArtemisArc::new(
            f,
            archive_encoding,
            config,
            filename,
        )?))
    }

    fn build_script_from_reader<'a>(
        &self,
        reader: Box<dyn ReadSeek + Send + Sync + 'a>,
        filename: &str,
        _encoding: Encoding,
        archive_encoding: Encoding,
        config: &ExtraConfig,
        _archive: Option<&Box<dyn Script>>,
    ) -> Result<Box<dyn Script + Send + Sync + 'a>> {
        Ok(Box::new(ArtemisArc::new(
            reader,
            archive_encoding,
            config,
            filename,
        )?))
    }

    fn extensions(&self) -> &'static [&'static str] {
        gen_artemis_arc_ext!()
    }

    fn is_archive(&self) -> bool {
        true
    }

    fn script_type(&self) -> &'static ScriptType {
        &ScriptType::ArtemisArc
    }

    fn is_this_format(&self, _filename: &str, buf: &[u8], buf_len: usize) -> Option<u8> {
        if buf_len >= 3 && (buf.starts_with(b"pf6") || buf.starts_with(b"pf8")) {
            return Some(10);
        }
        None
    }

    fn create_archive(
        &self,
        filename: &str,
        files: &[&str],
        encoding: Encoding,
        config: &ExtraConfig,
    ) -> Result<Box<dyn Archive>> {
        let f = std::fs::File::options()
            .write(true)
            .read(true)
            .create(true)
            .truncate(true)
            .open(filename)?;
        Ok(Box::new(ArtemisArcWriter::new(f, files, encoding, config)?))
    }
}

#[derive(Debug, Clone, StructPack, StructUnpack)]
struct PfsEntryHeader {
    #[pstring(u32)]
    name: String,
    _unk: u32,
    offset: u32,
    size: u32,
}

#[derive(Debug)]
/// The Artemis PFS archive script.
pub struct ArtemisArc<'a, T: Read + Seek + std::fmt::Debug + Send + Sync + 'a> {
    reader: Arc<Mutex<T>>,
    entries: Vec<PfsEntryHeader>,
    xor_key: Option<[u8; 20]>,
    output_ext: Option<String>,
    _mark: std::marker::PhantomData<&'a ()>,
}

impl<'b, T: Read + Seek + std::fmt::Debug + Send + Sync + 'b> ArtemisArc<'b, T> {
    /// Creates a new Artemis PFS archive script.
    ///
    /// * `reader` - The reader for the archive.
    /// * `archive_encoding` - The encoding used for the archive.
    /// * `config` - Extra configuration options.
    /// * `filename` - The name of the archive file.
    pub fn new(
        mut reader: T,
        archive_encoding: Encoding,
        _config: &ExtraConfig,
        filename: &str,
    ) -> Result<Self> {
        let mut magic = [0; 2];
        reader.read_exact(&mut magic)?;
        if &magic != b"pf" {
            return Err(anyhow::anyhow!(
                "Invalid Artemis archive magic: {:?}",
                magic
            ));
        }
        let version = reader.read_u8()?;
        if version != b'6' && version != b'8' {
            return Err(anyhow::anyhow!(
                "Unsupported Artemis archive version: {}",
                version
            ));
        }
        let index_size = reader.read_u32()?;
        let file_count = reader.read_u32()?;
        let mut entries = Vec::with_capacity(file_count as usize);
        for _ in 0..file_count {
            let header = reader.read_struct(false, archive_encoding, &None)?;
            entries.push(header);
        }
        let xor_key = if version == b'8' {
            reader.seek(SeekFrom::Start(7))?;
            let mut sha = IoWrapper(sha1::Sha1::default());
            let ra = &mut reader;
            let mut r = ra.take(index_size as u64);
            std::io::copy(&mut r, &mut sha)?;
            sha.flush()?;
            let result = sha.0.finalize();
            let mut xor_key = [0u8; 20];
            xor_key.copy_from_slice(&result);
            Some(xor_key)
        } else {
            None
        };
        let output_ext = std::path::Path::new(filename)
            .extension()
            .filter(|s| *s != "pfs")
            .map(|s| s.to_string_lossy().to_string());
        Ok(ArtemisArc {
            reader: Arc::new(Mutex::new(reader)),
            entries,
            xor_key,
            output_ext,
            _mark: std::marker::PhantomData,
        })
    }
}

impl<'b, T: Read + Seek + std::fmt::Debug + Send + Sync + 'b> Script for ArtemisArc<'b, T> {
    fn default_output_script_type(&self) -> OutputScriptType {
        OutputScriptType::Json
    }

    fn default_format_type(&self) -> FormatOptions {
        FormatOptions::None
    }

    fn is_archive(&self) -> bool {
        true
    }

    fn iter_archive_filename<'a>(
        &'a self,
    ) -> Result<Box<dyn Iterator<Item = Result<String>> + 'a>> {
        Ok(Box::new(
            self.entries.iter().map(|header| Ok(header.name.clone())),
        ))
    }

    fn iter_archive_offset<'a>(&'a self) -> Result<Box<dyn Iterator<Item = Result<u64>> + 'a>> {
        Ok(Box::new(
            self.entries.iter().map(|header| Ok(header.offset as u64)),
        ))
    }

    fn open_file<'a>(&'a self, index: usize) -> Result<Box<dyn ArchiveContent + Send + Sync + 'a>> {
        if index >= self.entries.len() {
            return Err(anyhow::anyhow!(
                "Index out of bounds: {} (max: {})",
                index,
                self.entries.len()
            ));
        }
        let header = &self.entries[index];
        let mut entry = Entry {
            header: header.clone(),
            reader: self.reader.clone(),
            pos: 0,
            script_type: None,
            xor_key: self.xor_key.clone(),
        };
        let mut header = [0; 0x20];
        let readed = entry.read(&mut header)?;
        entry.pos = 0;
        entry.script_type = detect_script_type(&header, readed, &entry.header.name);
        Ok(Box::new(entry))
    }

    fn archive_output_ext<'a>(&'a self) -> Option<&'a str> {
        self.output_ext.as_ref().map(|s| s.as_str())
    }
}

#[derive(Debug)]
struct Entry<T: Read + Seek + std::fmt::Debug> {
    header: PfsEntryHeader,
    reader: Arc<Mutex<T>>,
    pos: u64,
    script_type: Option<ScriptType>,
    xor_key: Option<[u8; 20]>,
}

impl<T: Read + Seek + std::fmt::Debug + Send + Sync> ArchiveContent for Entry<T> {
    fn name(&self) -> &str {
        &self.header.name
    }

    fn size(&self) -> Option<u64> {
        Some(self.header.size as u64)
    }

    fn script_type(&self) -> Option<&ScriptType> {
        self.script_type.as_ref()
    }

    fn to_data<'a>(&'a mut self) -> Result<Box<dyn ReadSeek + Send + Sync + 'a>> {
        Ok(Box::new(self))
    }
}

impl<T: Read + Seek + std::fmt::Debug> Read for Entry<T> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let mut reader = self.reader.lock().map_err(|e| {
            std::io::Error::new(
                std::io::ErrorKind::Other,
                format!("Failed to lock mutex: {}", e),
            )
        })?;
        reader.seek(SeekFrom::Start(self.header.offset as u64 + self.pos))?;
        let bytes_read = buf.len().min(self.header.size as usize - self.pos as usize);
        if bytes_read == 0 {
            return Ok(0);
        }
        let bytes_read = reader.read(&mut buf[..bytes_read])?;
        if let Some(xor_key) = &self.xor_key {
            for i in 0..bytes_read {
                let l = (self.pos + i as u64) % 20;
                buf[i] ^= xor_key[l as usize];
            }
        }
        self.pos += bytes_read as u64;
        Ok(bytes_read)
    }
}

impl<T: Read + Seek + std::fmt::Debug> Seek for Entry<T> {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        let new_pos = match pos {
            SeekFrom::Start(offset) => offset,
            SeekFrom::End(offset) => {
                if offset < 0 {
                    if (-offset) as u64 > self.header.size as u64 {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::InvalidInput,
                            "Seek from end exceeds file length",
                        ));
                    }
                    self.header.size as u64 - (-offset) as u64
                } else {
                    self.header.size as u64 + offset as u64
                }
            }
            SeekFrom::Current(offset) => {
                if offset < 0 {
                    if (-offset) as u64 > self.pos {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::InvalidInput,
                            "Seek from current exceeds current position",
                        ));
                    }
                    self.pos.saturating_sub((-offset) as u64)
                } else {
                    self.pos + offset as u64
                }
            }
        };
        self.pos = new_pos;
        Ok(self.pos)
    }

    fn stream_position(&mut self) -> std::io::Result<u64> {
        Ok(self.pos)
    }
}

/// The Artemis PFS archive writer.
pub struct ArtemisArcWriter<T: Write + Seek + Read> {
    writer: T,
    headers: HashMap<String, PfsEntryHeader>,
    encoding: Encoding,
    disable_xor: bool,
    index_size: u32,
}

impl<T: Write + Seek + Read> ArtemisArcWriter<T> {
    /// Creates a new Artemis PFS archive writer.
    ///
    /// * `writer` - The writer for the archive.
    /// * `files` - The list of files to include in the archive.
    /// * `encoding` - The encoding used for the archive.
    /// * `config` - Extra configuration options.
    pub fn new(
        mut writer: T,
        files: &[&str],
        encoding: Encoding,
        config: &ExtraConfig,
    ) -> Result<Self> {
        writer.write_all(if config.artemis_arc_disable_xor {
            b"pf6"
        } else {
            b"pf8"
        })?;
        writer.write_u32(0)?; // Placeholder for index size
        writer.write_u32(files.len() as u32)?;
        let mut headers = HashMap::new();
        for file in files {
            let header = PfsEntryHeader {
                name: file.to_string(),
                _unk: 0,
                offset: 0,
                size: 0,
            };
            header.pack(&mut writer, false, encoding, &None)?;
            headers.insert(file.to_string(), header);
        }
        // Reserve space for the official Artemis trailing offset table:
        // u32 (count + 1), (count + 1) * (u32 end_of_name, u32 0), u32 trailing_table_offset
        let trailing_off = (writer.stream_position()? - 7) as u32;
        let trailing_count = files.len() as u32 + 1;
        writer.write_u32(trailing_count)?;
        for _ in 0..trailing_count {
            writer.write_u32(0)?;
            writer.write_u32(0)?;
        }
        writer.write_u32(trailing_off)?;
        let size = writer.stream_position()?;
        let index_size = u32::try_from(size - 7)
            .map_err(|_| anyhow::anyhow!("PFS index size exceeds 32-bit limit"))?;
        writer.write_u32_at(3, index_size)?;
        Ok(ArtemisArcWriter {
            writer,
            headers,
            encoding,
            disable_xor: config.artemis_arc_disable_xor,
            index_size,
        })
    }
}

impl<T: Write + Seek + Read> Archive for ArtemisArcWriter<T> {
    fn new_file<'a>(
        &'a mut self,
        name: &str,
        _size: Option<u64>,
    ) -> Result<Box<dyn WriteSeek + 'a>> {
        let entry = self
            .headers
            .get_mut(name)
            .ok_or_else(|| anyhow::anyhow!("File '{}' not found in archive", name))?;
        if entry.offset != 0 || entry.size != 0 {
            return Err(anyhow::anyhow!("File '{}' already exists in archive", name));
        }
        self.writer.seek(SeekFrom::End(0))?;
        let offset = self.writer.stream_position()?;
        entry.offset = u32::try_from(offset).map_err(|_| {
            anyhow::anyhow!(
                "Archive offset {} for '{}' exceeds 32-bit PFS limit",
                offset,
                name
            )
        })?;
        let file = ArtemisArcFile {
            header: entry,
            writer: &mut self.writer,
            pos: 0,
        };
        Ok(Box::new(file))
    }

    fn write_header(&mut self) -> Result<()> {
        self.writer.seek(SeekFrom::Start(11))?;
        let mut files = self.headers.values().collect::<Vec<_>>();
        files.sort_by_key(|d| d.offset);
        let mut end_of_names = Vec::with_capacity(files.len());
        for file in files.iter() {
            file.pack(&mut self.writer, false, self.encoding, &None)?;
            // Points to the start of (_unk, offset, size) relative to index start (file offset 7)
            let end_of_name = (self.writer.stream_position()? - 7 - 12) as u32;
            end_of_names.push(end_of_name);
        }
        let trailing_off = (self.writer.stream_position()? - 7) as u32;
        self.writer.write_u32((files.len() + 1) as u32)?;
        for end_of_name in end_of_names {
            self.writer.write_u32(end_of_name)?;
            self.writer.write_u32(0)?;
        }
        // Sentinel entry + offset of trailing table relative to index start
        self.writer.write_u32(0)?;
        self.writer.write_u32(0)?;
        self.writer.write_u32(trailing_off)?;

        if !self.disable_xor {
            self.writer.seek(SeekFrom::Start(7))?;
            let mut sha = IoWrapper(sha1::Sha1::default());
            let w = &mut self.writer;
            let mut header = w.take(self.index_size as u64);
            std::io::copy(&mut header, &mut sha)?;
            sha.flush()?;
            let result = sha.0.finalize();
            let mut xor_key = [0u8; 20];
            xor_key.copy_from_slice(&result);
            // 64 KiB buffer aligned to 20-byte SHA-1 key length
            let mut buf = vec![0u8; 65540];
            for file in files.iter() {
                self.writer.seek(SeekFrom::Start(file.offset as u64))?;
                let mut pos = 0u32;
                while pos < file.size {
                    let bytes_to_read = (file.size - pos).min(buf.len() as u32) as usize;
                    let bytes_read = self.writer.read(&mut buf[..bytes_to_read])?;
                    if bytes_read == 0 {
                        return Err(anyhow::anyhow!(
                            "Unexpected end of file while reading '{}'",
                            file.name
                        ));
                    }
                    for i in 0..bytes_read {
                        let l = (pos as usize + i) % 20;
                        buf[i] ^= xor_key[l];
                    }
                    self.writer.seek_relative(-(bytes_read as i64))?;
                    self.writer.write_all(&buf[..bytes_read])?;
                    pos += bytes_read as u32;
                }
            }
        }
        Ok(())
    }
}

/// The Artemis PFS archive file writer.
pub struct ArtemisArcFile<'a, T: Write + Seek> {
    header: &'a mut PfsEntryHeader,
    writer: &'a mut T,
    pos: u64,
}

impl<'a, T: Write + Seek> Write for ArtemisArcFile<'a, T> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let end = self.pos.checked_add(buf.len() as u64).ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, "PFS file size overflow")
        })?;
        if end > u32::MAX as u64 || (self.header.offset as u64) + end > u32::MAX as u64 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Archive size exceeds 32-bit PFS limit",
            ));
        }
        self.writer
            .seek(SeekFrom::Start(self.header.offset as u64 + self.pos))?;
        let bytes_written = self.writer.write(buf)?;
        self.pos += bytes_written as u64;
        self.header.size = self.header.size.max(self.pos as u32);
        Ok(bytes_written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.writer.flush()
    }
}

impl<'a, T: Write + Seek> Seek for ArtemisArcFile<'a, T> {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        let new_pos = match pos {
            SeekFrom::Start(offset) => offset,
            SeekFrom::End(offset) => {
                if offset < 0 {
                    if (-offset) as u64 > self.header.size as u64 {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::InvalidInput,
                            "Seek from end exceeds file length",
                        ));
                    }
                    self.header.size as u64 - (-offset) as u64
                } else {
                    self.header.size as u64 + offset as u64
                }
            }
            SeekFrom::Current(offset) => {
                if offset < 0 {
                    if (-offset) as u64 > self.pos {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::InvalidInput,
                            "Seek from current exceeds current position",
                        ));
                    }
                    self.pos.saturating_sub((-offset) as u64)
                } else {
                    self.pos + offset as u64
                }
            }
        };
        self.pos = new_pos;
        Ok(self.pos)
    }

    fn stream_position(&mut self) -> std::io::Result<u64> {
        Ok(self.pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn roundtrip_pfs(disable_xor: bool) {
        let mut config = ExtraConfig::default();
        config.artemis_arc_disable_xor = disable_xor;
        let files = ["system\\init.lua", "script\\01.ast"];
        let payloads: [&[u8]; 2] = [b"init_payload_1234567890_abcdef", b"astver = 2.0\nast = {}\n"];

        let mut cursor = Cursor::new(Vec::<u8>::new());
        {
            let mut writer =
                ArtemisArcWriter::new(&mut cursor, &files, Encoding::Utf8, &config).unwrap();
            for (name, data) in files.iter().zip(payloads.iter()) {
                let mut f = writer.new_file(name, Some(data.len() as u64)).unwrap();
                f.write_all(data).unwrap();
            }
            writer.write_header().unwrap();
        }

        let buf = cursor.into_inner();
        assert_eq!(&buf[0..3], if disable_xor { b"pf6" } else { b"pf8" });

        // Verify trailing offset table format inside index_blob
        let idx_sz = u32::from_le_bytes(buf[3..7].try_into().unwrap()) as usize;
        let idx = &buf[7..7 + idx_sz];
        let count = u32::from_le_bytes(idx[0..4].try_into().unwrap()) as usize;
        assert_eq!(count, files.len());

        let mut pos = 4usize;
        let mut expected_ends = Vec::with_capacity(count);
        for _ in 0..count {
            let nlen = u32::from_le_bytes(idx[pos..pos + 4].try_into().unwrap()) as usize;
            let end_of_name = (pos + 4 + nlen) as u32;
            expected_ends.push(end_of_name);
            pos = end_of_name as usize + 12;
        }
        let t_off = u32::from_le_bytes(idx[idx_sz - 4..idx_sz].try_into().unwrap()) as usize;
        assert_eq!(t_off, pos);
        let t_count = u32::from_le_bytes(idx[pos..pos + 4].try_into().unwrap()) as usize;
        assert_eq!(t_count, count + 1);
        for (i, &exp) in expected_ends.iter().enumerate() {
            let off = pos + 4 + i * 8;
            assert_eq!(u32::from_le_bytes(idx[off..off + 4].try_into().unwrap()), exp);
            assert_eq!(u32::from_le_bytes(idx[off + 4..off + 8].try_into().unwrap()), 0);
        }
        let sent_off = pos + 4 + count * 8;
        assert_eq!(u32::from_le_bytes(idx[sent_off..sent_off + 4].try_into().unwrap()), 0);
        assert_eq!(u32::from_le_bytes(idx[sent_off + 4..sent_off + 8].try_into().unwrap()), 0);

        // Verify ArtemisArc reader reads back exact payloads
        let arc = ArtemisArc::new(MemReader::new(buf), Encoding::Utf8, &config, "root.pfs").unwrap();
        for (i, expected) in payloads.iter().enumerate() {
            let mut entry = arc.open_file(i).unwrap();
            let mut out = Vec::new();
            entry.read_to_end(&mut out).unwrap();
            assert_eq!(out.as_slice(), *expected);
        }
    }

    #[test]
    fn test_pfs_pf8_roundtrip_and_trailing_table() {
        roundtrip_pfs(false);
    }

    #[test]
    fn test_pfs_pf6_roundtrip_and_trailing_table() {
        roundtrip_pfs(true);
    }
}
