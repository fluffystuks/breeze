use crate::paths::{write_utf8_file, Paths};
use std::io;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Core {
    #[default]
    Mihomo,
    MeowZ,
}

impl Core {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Mihomo => "mihomo",
            Self::MeowZ => "Breeze Core",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Mihomo => "mihomo",
            Self::MeowZ => "meowz",
        }
    }

    pub(crate) fn parse(name: &str) -> Option<Self> {
        match name {
            "mihomo" => Some(Self::Mihomo),
            "meowz" => Some(Self::MeowZ),
            _ => None,
        }
    }

    pub fn binary(self, paths: &Paths) -> PathBuf {
        match self {
            Self::Mihomo => paths.mihomo_bin.clone(),
            Self::MeowZ => {
                #[cfg(target_os = "macos")]
                return crate::system::core_switch::smoke_binary(paths).unwrap_or_else(|| {
                    PathBuf::from(crate::paths::MAC_CORE).with_file_name(self.name())
                });
                #[cfg(target_os = "linux")]
                return PathBuf::from("/usr/local/bin/meowz");
                #[cfg(windows)]
                paths
                    .cfg_dir
                    .join(self.name())
                    .with_extension(std::env::consts::EXE_EXTENSION)
            }
        }
    }

    // Preference alone never authorizes switching a service.
    pub fn preference(paths: &Paths) -> io::Result<Self> {
        let value = match std::fs::read_to_string(paths.core_txt()) {
            Ok(value) => value,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e),
        };
        Self::parse(value.trim())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "ожидается mihomo или meowz"))
    }

    pub fn save_preference(self, paths: &Paths) -> io::Result<()> {
        if self == Self::MeowZ && !cfg!(any(unix, all(windows, any(target_arch = "x86_64", target_arch = "aarch64")))) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Breeze Core доступен на Linux, macOS и Windows amd64/ARM64",
            ));
        }
        write_utf8_file(&paths.core_txt(), &format!("{}\n", self.name()))
    }
}

pub fn cmd_core(paths: &Paths, args: &[String]) -> i32 {
    let choice = match args {
        [] => match Core::preference(paths) {
            Ok(core) => core,
            Err(e) => {
                eprintln!("Не удалось прочитать core.txt ({e}). Ядро клиента — mihomo.");
                return 1;
            }
        },
        _ => {
            let parsed = match args {
                [name] if name == "breeze" => Some(Core::MeowZ),
                [name] => Core::parse(name),
                _ => None,
            };
            let Some(core) = parsed else {
                eprintln!("Использование: vpn core [mihomo|breeze]");
                return 1;
            };
            let result = crate::system::core_switch::select(paths, core);
            if let Err(e) = result {
                eprintln!("Не удалось выбрать ядро ({e}).");
                return 1;
            }
            core
        }
    };
    let managed = match crate::system::core_switch::managed(paths) {
        Ok(core) => core,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    println!("Ядро клиента: {}", managed.display_name());
    println!("Предпочтение: {}", choice.display_name());
    match crate::system::core_switch::observed(paths) {
        Ok(Some(core)) => println!("Обнаружен процесс: {}", core.name()),
        Ok(None) => println!("Процессы ядер не обнаружены."),
        Err(e) => eprintln!("Не удалось определить процесс ({e})."),
    }
    if choice == Core::MeowZ && managed != choice {
        println!("Сохранено предпочтение Breeze Core. Команда vpn on сейчас запускает mihomo.");
        if !paths.config_yaml().is_file() {
            println!("Создайте профиль через vpn add или vpn update и повторите vpn core breeze.");
        } else if !choice.binary(paths).is_file() {
            println!("Установите Breeze Core через vpn upgrade breeze и повторите vpn core breeze.");
        } else {
            println!("Чтобы проверить текущий профиль и применить выбор, выполните vpn core breeze.");
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::PrivateDir;
    use std::fs;

    #[test]
    fn preference_is_local_and_does_not_change_config() {
        let dir = PrivateDir::new(&std::env::temp_dir()).unwrap();
        let paths = Paths {
            cfg_dir: dir.0.clone(),
            mihomo_bin: dir.0.join("custom-mihomo"),
        };
        fs::write(paths.config_yaml(), "original").unwrap();
        assert_eq!(Core::preference(&paths).unwrap(), Core::Mihomo);
        assert!(!paths.core_txt().exists());
        assert_eq!(Core::Mihomo.binary(&paths), paths.mihomo_bin);
        assert_eq!(Core::MeowZ.binary(&paths).file_stem().unwrap(), "meowz");

        for invalid in ["", "../meowz", "mihomo\nmeowz"] {
            fs::write(paths.core_txt(), invalid).unwrap();
            assert_eq!(
                Core::preference(&paths).unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
        }
        Core::Mihomo.save_preference(&paths).unwrap();
        let result = Core::MeowZ.save_preference(&paths);
        if cfg!(any(unix, all(windows, any(target_arch = "x86_64", target_arch = "aarch64")))) {
            result.unwrap();
            assert_eq!(Core::preference(&paths).unwrap(), Core::MeowZ);
            Core::Mihomo.save_preference(&paths).unwrap();
        } else {
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Unsupported);
        }
        assert_eq!(Core::preference(&paths).unwrap(), Core::Mihomo);
        assert_eq!(fs::read_to_string(paths.config_yaml()).unwrap(), "original");
    }
}
