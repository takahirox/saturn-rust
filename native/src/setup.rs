//! The player's options and the machine they ask for: the desktop's command
//! line, and the same words read from a file on Android.
//!
//! ```text
//! <bios> [<disc.cue|disc.chd|disc.iso>] [options]
//! ```
//!
//! Without a disc the console starts with its drive empty.
//!
//! `--save <file>` keeps the console's backup memory and clock in that file;
//! without it nothing is stored and the console starts new every time.
//! `--cartridge <none|memory|ram1|ram4>` puts a memory cartridge or 1 or
//! 4 MiB of expansion RAM in the slot. A memory cartridge's contents are
//! kept in `<file>.cartridge` beside the save file.
//!
//! Where the program holds its files open, as the Android activity holds
//! what a person chose, `fd:<n>` in place of a name is the open descriptor
//! `n`. A disc given so is a CHD or an ISO image, told apart by its first
//! bytes.
//!
//! Options for measurements:
//!
//! ```text
//! --route <file>        lines of "<field> <hex button mask>", replacing the keyboard
//! --fields <n>          stop after n fields and print a report
//! --measure-from <n>    the report's window starts at field n
//! --unpaced             as fast as the board runs
//! --owner thread|inline|local
//! --video window|offscreen|none
//! --digest              digest every field's video commands and sound
//! --spin <microseconds> spin this long before each field's deadline (default 0)
//! --no-deadlines        leave the board thread in the ordinary scheduling class
//! --hold-spin <microseconds> spin this long for the owner's answer (default 50)
//! --timed               the timed SH-2 tier instead of the lean one
//! --immediate           present without waiting for the display's refresh
//! --mute                no sound device
//! --volume <0..1>       scale the sound; 0 keeps the device open and silent
//! --report <file>       write the report there instead of standard output
//! ```
//!
//! Scheduling requests for Android and Linux, each off unless asked for
//! (`scheduling.rs`):
//!
//! ```text
//! --nice <n>            the board thread's nice value
//! --nice-helpers <n>    the sound owner's and the video thread's
//! --pin prime|big|<cpu,cpu,...>          the cores the board thread may run on
//! --pin-helpers prime|big|<cpu,cpu,...>  the sound owner's and the video thread's
//! --hint <milliseconds> a performance hint session for the board thread with
//!                       this target for a field's work (Android 13 and later)
//! ```
use crate::player::{self, Options, Owner, Video};
use saturn_rust::{Boot, Machine, cartridge::Cartridge, media::Media};
use std::{fs, path::Path, time::Duration};

pub type Failure = Box<dyn std::error::Error>;

/// What the words asked for.
pub struct Command {
    pub bios: String,
    pub disc: Option<String>,
    pub options: Options,
    /// The lean SH-2 tier, the browser player's default.
    pub lean: bool,
    pub mute: bool,
    pub volume: f32,
    pub report: Option<String>,
    /// The local date and time the console's clock starts at, as
    /// `Machine::smpc_rtc_snapshot` takes them; `None` leaves the clock as
    /// the save file has it. No option names it: the Android activity does.
    pub clock: Option<[u32; 8]>,
    /// What is in the cartridge slot.
    pub cartridge: Cartridge,
}

/// A cartridge by its option's word.
pub fn cartridge(word: &str) -> Option<Cartridge> {
    Some(match word {
        "none" => Cartridge::None,
        "memory" => Cartridge::Backup,
        "ram1" => Cartridge::Ram1MiB,
        "ram4" => Cartridge::Ram4MiB,
        _ => return None,
    })
}

/// A file's bytes. `fd:<n>` is a descriptor this process holds. It is read
/// by position and left open: its own offset is neither used nor moved, so
/// two threads may read one descriptor at once. One that has no positions,
/// a pipe, is read to its end and gives its bytes only once.
fn read(path: &str) -> std::io::Result<Vec<u8>> {
    #[cfg(unix)]
    if let Some(number) = path.strip_prefix("fd:") {
        use std::{
            io::{ErrorKind, Read},
            mem::ManuallyDrop,
            os::{fd::FromRawFd, unix::fs::FileExt},
        };
        /// `ESPIPE`, on Linux, Android and macOS alike.
        const NO_POSITIONS: i32 = 29;
        let number = number
            .parse::<u16>()
            .map_err(|_| std::io::Error::other(format!("{path} names no descriptor")))?;
        // SAFETY: the descriptor stays its owner's. `ManuallyDrop` keeps
        // this `File` from closing it, and a number that is not open only
        // makes the read fail.
        let file = ManuallyDrop::new(unsafe { fs::File::from_raw_fd(number.into()) });
        // One byte more than the length says, at which the end is found
        // without the buffer, a whole disc, being made anew to look for it.
        let mut bytes = vec![0; file.metadata()?.len() as usize + 1];
        let mut filled = 0;
        loop {
            if filled == bytes.len() {
                // Longer than its length said, as where that is 0.
                bytes.resize(filled + (1 << 16), 0);
            }
            match file.read_at(&mut bytes[filled..], filled as u64) {
                Ok(0) => break,
                Ok(count) => filled += count,
                Err(error) if error.kind() == ErrorKind::Interrupted => (),
                Err(error) if filled == 0 && error.raw_os_error() == Some(NO_POSITIONS) => {
                    bytes.clear();
                    (&*file).read_to_end(&mut bytes)?;
                    return Ok(bytes);
                }
                Err(error) => return Err(error),
            }
        }
        bytes.truncate(filled);
        return Ok(bytes);
    }
    fs::read(path)
}

/// The first bytes of a CHD file.
const CHD: &[u8] = b"MComprHD";

/// The disc in the file of that name.
pub fn media(path: &str) -> Result<Media, Failure> {
    if path.starts_with("fd:") {
        let bytes = read(path)?;
        return Ok(if bytes.starts_with(CHD) {
            Media::chd_owned(bytes)?
        } else {
            Media::iso_owned(bytes)?
        });
    }
    let kind = Path::new(path)
        .extension()
        .map(|kind| kind.to_string_lossy().to_ascii_lowercase());
    if kind.as_deref() == Some("chd") {
        return Ok(Media::chd_owned(fs::read(path)?)?);
    }
    if kind.as_deref() != Some("cue") {
        return Ok(Media::iso_owned(fs::read(path)?)?);
    }
    let cue = fs::read_to_string(path)?;
    let names: Vec<&str> = cue
        .lines()
        .filter_map(|line| line.trim().strip_prefix("FILE \""))
        .filter_map(|rest| rest.split('"').next())
        .collect();
    let directory = Path::new(path).parent().unwrap_or(Path::new("."));
    let (mut bytes, mut ranges) = (Vec::new(), Vec::new());
    for name in names {
        let file = fs::read(directory.join(name))?;
        ranges.push((name, bytes.len()..bytes.len() + file.len()));
        bytes.extend_from_slice(&file);
    }
    Ok(Media::cue_owned(&cue, &ranges, bytes)?)
}

fn route(path: &str) -> Result<Vec<(u64, u16)>, Failure> {
    let mut route = Vec::new();
    for line in fs::read_to_string(path)?.lines() {
        let mut words = line.split_whitespace();
        if let (Some(field), Some(mask)) = (words.next(), words.next()) {
            route.push((field.parse()?, u16::from_str_radix(mask, 16)?));
        }
    }
    Ok(route)
}

/// Read the words after the program's name. The route's file is read here;
/// the BIOS and the disc are read by [`Command::machine`].
pub fn parse(mut arguments: impl Iterator<Item = String>) -> Result<Command, Failure> {
    let mut paths = Vec::new();
    let mut options = Options {
        owner: Owner::Thread,
        video: Video::Window,
        paced: true,
        fields: None,
        measure_from: 0,
        route: Vec::new(),
        digest: false,
        spin: Duration::ZERO,
        hold_spin: Duration::from_micros(50),
        immediate: false,
        deadlines: true,
        save: None,
        report: false,
        scheduling: Default::default(),
    };
    let (mut lean, mut mute, mut report, mut volume) = (true, false, None, 1.0f32);
    let mut slot = Cartridge::None;
    while let Some(argument) = arguments.next() {
        let mut value = || arguments.next().ok_or(format!("{argument} needs a value"));
        match argument.as_str() {
            "--route" => options.route = route(&value()?)?,
            "--fields" => options.fields = Some(value()?.parse()?),
            "--measure-from" => options.measure_from = value()?.parse()?,
            "--unpaced" => options.paced = false,
            "--digest" => options.digest = true,
            "--timed" => lean = false,
            "--immediate" => options.immediate = true,
            "--no-deadlines" => options.deadlines = false,
            "--mute" => mute = true,
            "--volume" => {
                volume = value()?.parse()?;
                if !(0.0..=1.0).contains(&volume) {
                    return Err("--volume takes 0 to 1".into());
                }
            }
            "--spin" => options.spin = Duration::from_micros(value()?.parse()?),
            "--hold-spin" => options.hold_spin = Duration::from_micros(value()?.parse()?),
            "--report" => report = Some(value()?),
            "--cartridge" => {
                slot =
                    cartridge(&value()?).ok_or("--cartridge takes none, memory, ram1 or ram4")?;
            }
            "--save" => options.save = Some((value()?.into(), 0)),
            "--owner" => {
                options.owner = match value()?.as_str() {
                    "thread" => Owner::Thread,
                    "inline" => Owner::Inline,
                    "local" => Owner::Local,
                    other => return Err(format!("Unknown owner {other}").into()),
                }
            }
            "--video" => {
                options.video = match value()?.as_str() {
                    "window" => Video::Window,
                    "offscreen" => Video::Offscreen,
                    "none" => Video::None,
                    other => return Err(format!("Unknown video {other}").into()),
                }
            }
            "--nice" => options.scheduling.nice = Some(value()?.parse()?),
            "--nice-helpers" => options.scheduling.nice_helpers = Some(value()?.parse()?),
            "--pin" => options.scheduling.pin = Some(value()?.parse()?),
            "--pin-helpers" => options.scheduling.pin_helpers = Some(value()?.parse()?),
            "--hint" => {
                let target: f64 = value()?.parse()?;
                if !(0.1..=1000.0).contains(&target) {
                    return Err("--hint takes 0.1 to 1000 milliseconds".into());
                }
                options.scheduling.hint = Some(Duration::from_secs_f64(target / 1e3));
            }
            _ if argument.starts_with("--") => {
                return Err(format!("Unknown option {argument}").into());
            }
            _ => paths.push(argument),
        }
    }
    let mut paths = paths.into_iter();
    let (Some(bios), disc, None) = (paths.next(), paths.next(), paths.next()) else {
        return Err("Usage: saturn-native <bios> [<disc.cue|disc.chd|disc.iso>] [options]".into());
    };
    // Per-field times are kept for a run of a set length only.
    options.report = options.fields.is_some();
    Ok(Command {
        bios,
        disc,
        options,
        lean,
        mute,
        volume,
        report,
        clock: None,
        cartridge: slot,
    })
}

impl Command {
    /// The machine with the disc in it, started on the BIOS, set up as the
    /// browser player sets its own up. A save file is restored into it.
    pub fn machine(&mut self) -> Result<Machine, Failure> {
        let mut machine = Machine::new();
        if !machine.enable_video_transport(true) {
            return Err("The video transport needs a new machine".into());
        }
        // Before the save file: a memory cartridge takes its own from it.
        machine
            .set_cartridge(self.cartridge)
            .map_err(|error| format!("{error:?}"))?;
        if let Some((path, written)) = &mut self.options.save {
            *written = player::restore(&mut machine, path)?;
        }
        if let Some(clock) = &self.clock {
            // What else the console's battery keeps stays as restored.
            let snapshot = machine.smpc_rtc_snapshot(clock)?;
            machine.restore_smpc_battery(&snapshot, 0)?;
        }
        if let Some(disc) = &self.disc {
            machine.mount_media(media(disc)?);
        }
        machine
            .reset(Boot::ExternalBios(&read(&self.bios)?))
            .map_err(|error| format!("{error:?}"))?;
        // The browser player's defaults: relaxed timing, the lean SH-2 tier.
        machine.set_fast_mode(true);
        machine.set_lean_cpu(self.lean);
        Ok(machine)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{io::Write, os::fd::AsRawFd};

    fn words(text: &str) -> impl Iterator<Item = String> {
        text.split(' ').map(String::from)
    }

    #[test]
    fn a_disc_is_not_needed() {
        let command = parse(words("bios.bin --fields 3")).unwrap();
        assert_eq!((command.bios.as_str(), command.disc), ("bios.bin", None));
        let command = parse(words("bios.bin disc.chd")).unwrap();
        assert_eq!(command.disc.as_deref(), Some("disc.chd"));
        assert!(parse(words("--fields 3")).is_err());
        assert!(parse(words("bios.bin disc.chd other.chd")).is_err());
    }

    #[test]
    fn a_memory_cartridge_keeps_a_file_of_its_own() {
        let directory = std::env::temp_dir();
        let bios = directory.join(format!("saturn-native-cart-bios-{}", std::process::id()));
        let save = directory.join(format!("saturn-native-cart-save-{}", std::process::id()));
        let cartridge = player::cartridge_file(&save);
        fs::write(&bios, vec![0u8; 512 * 1024]).unwrap();
        let arguments = |slot: &str| {
            let words = [
                bios.to_str().unwrap(),
                "--save",
                save.to_str().unwrap(),
                "--cartridge",
                slot,
            ];
            parse(words.into_iter().map(String::from)).unwrap()
        };
        // Without the cartridge only the console's file is written.
        let machine = arguments("ram4").machine().unwrap();
        assert_eq!(machine.cartridge(), Cartridge::Ram4MiB);
        player::save(&machine, &save).unwrap();
        assert!(save.exists() && !cartridge.exists());
        // With it both are, and what the cartridge holds comes back.
        let mut machine = arguments("memory").machine().unwrap();
        let mut memory = machine.cartridge_backup_ram().unwrap().to_vec();
        let last = memory.len() - 1;
        memory[last] ^= 0x5a;
        machine.import_cartridge_backup_ram(&memory).unwrap();
        player::save(&machine, &save).unwrap();
        let machine = arguments("memory").machine().unwrap();
        assert!(machine.cartridge_backup_ram().unwrap() == memory.as_slice());
        // Another cartridge in the slot leaves the file alone.
        let before = fs::read(&cartridge).unwrap();
        let machine = arguments("none").machine().unwrap();
        player::save(&machine, &save).unwrap();
        assert!(fs::read(&cartridge).unwrap() == before);
        // A console without a save file of its own takes the cartridge
        // that is there, and writes it back as it was.
        fs::remove_file(&save).unwrap();
        let machine = arguments("memory").machine().unwrap();
        assert!(machine.cartridge_backup_ram().unwrap() == memory.as_slice());
        player::save(&machine, &save).unwrap();
        assert!(fs::read(&cartridge).unwrap() == before);
        // A file that is not whole, or not one of these, is refused, not
        // taken for an empty one, and is left as it is.
        for damaged in [&before[..before.len() - 1], &before[8..], &[0u8; 4][..]] {
            fs::write(&cartridge, damaged).unwrap();
            assert!(arguments("memory").machine().is_err());
            assert!(fs::read(&cartridge).unwrap() == damaged);
        }
        assert!(arguments("none").machine().is_ok());
        assert!(
            parse(
                ["bios.bin", "--cartridge", "ram2"]
                    .into_iter()
                    .map(String::from)
            )
            .is_err()
        );
        for file in [&bios, &save, &cartridge] {
            fs::remove_file(file).unwrap();
        }
    }

    #[test]
    fn a_pipe_is_read_to_its_end_once() {
        let (reader, mut writer) = std::io::pipe().unwrap();
        writer.write_all(b"no positions").unwrap();
        drop(writer);
        let name = format!("fd:{}", reader.as_raw_fd());
        assert_eq!(read(&name).unwrap(), b"no positions");
        assert_eq!(read(&name).unwrap(), b"");
    }

    #[test]
    fn a_console_without_a_disc_starts_with_its_clock_set() {
        // A BIOS of the right length, never run.
        let path = std::env::temp_dir().join(format!("saturn-native-bios-{}", std::process::id()));
        fs::write(&path, vec![0u8; 512 * 1024]).unwrap();
        let mut command = parse([path.to_str().unwrap().to_string()].into_iter()).unwrap();
        let unset = command.machine().unwrap().export_smpc_battery();
        command.clock = Some([2026, 12, 31, 4, 23, 59, 58, 500]);
        let set = command.machine().unwrap().export_smpc_battery();
        assert_ne!(set, unset);
        // The same time again gives the same clock; another does not.
        assert_eq!(command.machine().unwrap().export_smpc_battery(), set);
        command.clock = Some([2026, 12, 31, 4, 23, 59, 59, 500]);
        assert_ne!(command.machine().unwrap().export_smpc_battery(), set);
        // No thirteenth month.
        command.clock = Some([2026, 13, 31, 4, 23, 59, 58, 500]);
        assert!(command.machine().is_err());
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_descriptor_is_read_from_its_start_each_time_and_left_open() {
        let path = std::env::temp_dir().join(format!("saturn-native-fd-{}", std::process::id()));
        let mut file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path)
            .unwrap();
        file.write_all(b"MComprHD and more").unwrap();
        let name = format!("fd:{}", file.as_raw_fd());
        assert_eq!(read(&name).unwrap(), b"MComprHD and more");
        // The position was at the end; the descriptor is still open.
        assert_eq!(read(&name).unwrap(), b"MComprHD and more");
        file.write_all(b"!").unwrap();
        assert_eq!(read(&name).unwrap(), b"MComprHD and more!");
        // The descriptor's own position is where its owner left it.
        assert_eq!(std::io::Seek::stream_position(&mut file).unwrap(), 18);
        // Longer than one step of the search for the end, read by several
        // threads at once.
        let long: Vec<u8> = (0..300_000u32).map(|index| (index % 251) as u8).collect();
        std::io::Seek::rewind(&mut file).unwrap();
        file.write_all(&long).unwrap();
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| assert!(read(&name).unwrap() == long));
            }
        });
        // A file whose length is known is not made anew to find its end:
        // that would hold a disc twice.
        assert!(read(&name).unwrap().capacity() <= long.len() + 1);
        drop(file);
        fs::remove_file(&path).unwrap();
        assert!(read("fd:").is_err());
        assert!(read("fd:-1").is_err());
        assert!(read("fd:70000").is_err());
    }
}
