//! Taxa de atualização do monitor do jogo durante a imagem na TV do MiSTer.
//!
//! A TV varre a 60 Hz. Para a TV acompanhar os quadros do jogo sem pular nem repetir, o jogo tem
//! de entregar exatamente 60 quadros por segundo, e isso depende do monitor do PC: a 144 Hz um jogo
//! com sincronismo vertical entrega um quadro a cada 3 atualizações (48 por segundo). A 120 Hz
//! entrega a cada 2 (60 por segundo) e o PC continua fluido; sem 120 Hz, 60 Hz.
//!
//! A troca é temporária (`CDS_FULLSCREEN`, como a tela cheia dos jogos): não vai para as
//! configurações do Windows, volta quando a imagem para e, se o Client fechar no meio, o próprio
//! Windows volta a taxa de antes.

/// A taxa é múltipla de 60 (60, 120, 180, 240…) ou de 59,94 (o Windows mostra 59, 119, 239…)?
/// Nela o jogo entrega um quadro novo a cada 1, 2, 3… atualizações: 60 por segundo certinhos.
pub fn multipla_de_60(hz: u32) -> bool {
    let vezes = (f64::from(hz) / 60.0).round();
    vezes >= 1.0 && (f64::from(hz) - vezes * 60.0).abs() <= vezes
}

/// Taxa para a imagem na TV entre as que o monitor aceita na resolução atual: a maior múltipla de
/// 60 (240 Hz fica como está; 144 Hz vai para 120 Hz; 75 Hz para 60 Hz). `None`: a atual já é
/// múltipla de 60, ou o monitor não aceita nenhuma.
pub fn taxa_para_tv(aceitas: &[u32], atual: u32) -> Option<u32> {
    if multipla_de_60(atual) {
        return None;
    }
    let exatas = aceitas.iter().copied().filter(|hz| hz % 60 == 0).max();
    exatas.or_else(|| aceitas.iter().copied().filter(|hz| multipla_de_60(*hz)).max())
}

/// Quadros por segundo da TV para o monitor a `hz_do_pc` (a taxa exata da tela do jogo): a mesma,
/// ou a metade a 120 Hz, para a TV andar no mesmo passo dos quadros do jogo. Fora da faixa de 60 Hz
/// (a tela não está numa taxa múltipla de 60, ou a medida veio errada), 60 Hz: a TV de tubo não
/// mostra outra coisa (a 72 Hz ela perde o sincronismo e a tela vira listras).
pub fn hz_da_tv(hz_do_pc: f64) -> f64 {
    let vezes = (hz_do_pc / 60.0).round().max(1.0);
    let hz = hz_do_pc / vezes;
    if crate::steam::groovy::HZ_DA_TV.contains(&hz) { hz } else { 60.0 }
}

#[cfg(windows)]
mod windows_impl {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{DwmGetCompositionTimingInfo, DWM_TIMING_INFO};
    use windows::Win32::Graphics::Gdi::{
        ChangeDisplaySettingsExW, EnumDisplaySettingsW, GetMonitorInfoW, MonitorFromWindow, CDS_FULLSCREEN, CDS_TYPE, DEVMODEW,
        DISP_CHANGE_SUCCESSFUL, DM_DISPLAYFREQUENCY, ENUM_CURRENT_SETTINGS, ENUM_DISPLAY_SETTINGS_MODE, MONITORINFO, MONITORINFOEXW,
        MONITOR_DEFAULTTONEAREST,
    };

    /// Nome do monitor da janela, como o Windows o chama (`\\.\DISPLAY1`), terminado em zero.
    pub fn monitor_da_janela(hwnd: isize) -> Option<Vec<u16>> {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        unsafe {
            let monitor = MonitorFromWindow(HWND(hwnd as *mut std::ffi::c_void), MONITOR_DEFAULTTONEAREST);
            GetMonitorInfoW(monitor, (&raw mut info).cast::<MONITORINFO>()).ok().ok()?;
        }
        let fim = info.szDevice.iter().position(|c| *c == 0).unwrap_or(info.szDevice.len());
        Some(info.szDevice[..fim].iter().copied().chain([0]).collect())
    }

    fn modo(dispositivo: &[u16], numero: ENUM_DISPLAY_SETTINGS_MODE) -> Option<DEVMODEW> {
        let mut m = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
        unsafe { EnumDisplaySettingsW(PCWSTR(dispositivo.as_ptr()), numero, &mut m).as_bool().then_some(m) }
    }

    /// Resolução e taxa atuais do monitor.
    pub fn atual(dispositivo: &[u16]) -> Option<(u32, u32, u32)> {
        modo(dispositivo, ENUM_CURRENT_SETTINGS).map(|m| (m.dmPelsWidth, m.dmPelsHeight, m.dmDisplayFrequency))
    }

    /// Taxas que o monitor aceita na resolução `largura`×`altura`.
    pub fn taxas_aceitas(dispositivo: &[u16], largura: u32, altura: u32) -> Vec<u32> {
        let mut taxas: Vec<u32> = (0..)
            .map_while(|n| modo(dispositivo, ENUM_DISPLAY_SETTINGS_MODE(n)))
            .filter(|m| m.dmPelsWidth == largura && m.dmPelsHeight == altura)
            .map(|m| m.dmDisplayFrequency)
            .collect();
        taxas.sort_unstable();
        taxas.dedup();
        taxas
    }

    /// Taxa trocada; volta à de antes ao ser descartada.
    pub struct TaxaTemporaria {
        dispositivo: Vec<u16>,
    }

    impl Drop for TaxaTemporaria {
        fn drop(&mut self) {
            // Sem modo: volta ao que está nas configurações do Windows (a taxa de antes).
            unsafe {
                let _ = ChangeDisplaySettingsExW(PCWSTR(self.dispositivo.as_ptr()), None, None, CDS_TYPE(0), None);
            }
        }
    }

    /// Troca a taxa do monitor para `hz`, na mesma resolução, até a troca ser descartada.
    pub fn trocar_taxa(dispositivo: &[u16], hz: u32) -> Result<TaxaTemporaria, String> {
        let mut m = modo(dispositivo, ENUM_CURRENT_SETTINGS).ok_or("monitor sem o modo atual")?;
        m.dmDisplayFrequency = hz;
        m.dmFields = DM_DISPLAYFREQUENCY;
        let resultado = unsafe { ChangeDisplaySettingsExW(PCWSTR(dispositivo.as_ptr()), Some(&m), None, CDS_FULLSCREEN, None) };
        if resultado != DISP_CHANGE_SUCCESSFUL {
            return Err(format!("o monitor não aceitou {hz} Hz (código {})", resultado.0));
        }
        Ok(TaxaTemporaria { dispositivo: dispositivo.to_vec() })
    }

    /// Taxa exata do monitor `dispositivo` (por exemplo 119,98 Hz), lida da própria tela. A taxa da
    /// composição do Windows não serve: num PC com dois adaptadores de vídeo ela pode ser a de outra
    /// tela (num notebook com Intel e NVIDIA, veio 144 Hz com a tela do jogo já a 120 Hz).
    pub fn hz_do_monitor(dispositivo: &[u16]) -> Option<f64> {
        use windows::Win32::Devices::Display::{
            DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
            DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME, QDC_ONLY_ACTIVE_PATHS,
        };
        let nome: Vec<u16> = dispositivo.iter().copied().take_while(|c| *c != 0).collect();
        let (mut n_caminhos, mut n_modos) = (0u32, 0u32);
        unsafe { GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut n_caminhos, &mut n_modos).ok().ok()? };
        let mut caminhos = vec![DISPLAYCONFIG_PATH_INFO::default(); n_caminhos as usize];
        let mut modos = vec![DISPLAYCONFIG_MODE_INFO::default(); n_modos as usize];
        unsafe {
            QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut n_caminhos, caminhos.as_mut_ptr(), &mut n_modos, modos.as_mut_ptr(), None).ok().ok()?;
        }
        caminhos.truncate(n_caminhos as usize);
        caminhos.iter().find_map(|caminho| {
            let mut origem = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            origem.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            origem.header.size = size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
            origem.header.adapterId = caminho.sourceInfo.adapterId;
            origem.header.id = caminho.sourceInfo.id;
            if unsafe { DisplayConfigGetDeviceInfo(&mut origem.header) } != 0 {
                return None;
            }
            let fim = origem.viewGdiDeviceName.iter().position(|c| *c == 0).unwrap_or(origem.viewGdiDeviceName.len());
            let taxa = caminho.targetInfo.refreshRate;
            (origem.viewGdiDeviceName[..fim] == nome[..] && taxa.Denominator > 0).then(|| f64::from(taxa.Numerator) / f64::from(taxa.Denominator))
        })
    }

    /// Telas ligadas: nome do Windows e taxa exata de cada uma.
    pub fn telas() -> Vec<(String, Option<f64>)> {
        use windows::Win32::Graphics::Gdi::{EnumDisplayDevicesW, DISPLAY_DEVICEW, DISPLAY_DEVICE_ATTACHED_TO_DESKTOP};
        (0..16)
            .map_while(|i| {
                let mut d = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
                unsafe { EnumDisplayDevicesW(PCWSTR::null(), i, &mut d, 0).as_bool().then_some(d) }
            })
            .filter(|d| d.StateFlags.contains(DISPLAY_DEVICE_ATTACHED_TO_DESKTOP))
            .map(|d| {
                let fim = d.DeviceName.iter().position(|c| *c == 0).unwrap_or(d.DeviceName.len());
                let nome: Vec<u16> = d.DeviceName[..fim].iter().copied().chain([0]).collect();
                (String::from_utf16_lossy(&d.DeviceName[..fim]), hz_do_monitor(&nome))
            })
            .collect()
    }

    /// Troca **todas** as telas fora de múltiplo de 60 para a maior múltipla de 60 que aceitam,
    /// até as trocas serem descartadas. Não basta a tela do jogo: o Windows compõe todas as telas no
    /// mesmo ritmo, e com outra tela a 144 Hz a composição (e a captura) segue a 144 Hz, com os
    /// quadros do jogo em intervalos irregulares (medido: ~52 por segundo com a tela do jogo a 120 Hz).
    pub fn preparar_telas_para_tv() -> Vec<TaxaTemporaria> {
        telas()
            .into_iter()
            .filter_map(|(nome, _)| {
                let d: Vec<u16> = nome.encode_utf16().chain([0]).collect();
                let (l, a, hz) = atual(&d)?;
                let alvo = super::taxa_para_tv(&taxas_aceitas(&d, l, a), hz)?;
                match trocar_taxa(&d, alvo) {
                    Ok(troca) => Some(troca),
                    Err(e) => {
                        log::warn!("tela {nome}: {e}");
                        None
                    }
                }
            })
            .collect()
    }

    /// Período exato (s) de cada atualização da composição do Windows, no relógio do PC: o compasso
    /// em que os quadros capturados chegam. Com as telas em múltiplo de 60, o jogo entrega um quadro
    /// a cada `round(taxa / 60)` atualizações.
    pub fn periodo_da_composicao() -> Option<f64> {
        use windows::Win32::System::Performance::QueryPerformanceFrequency;
        let mut t = DWM_TIMING_INFO { cbSize: size_of::<DWM_TIMING_INFO>() as u32, ..Default::default() };
        let mut frequencia = 0i64;
        unsafe {
            DwmGetCompositionTimingInfo(HWND::default(), &mut t).ok()?;
            QueryPerformanceFrequency(&mut frequencia).ok()?;
        }
        (t.qpcRefreshPeriod > 0 && frequencia > 0).then(|| t.qpcRefreshPeriod as f64 / frequencia as f64)
    }

    /// Taxa da composição do Windows (só para comparar: pode ser a de outra tela).
    pub fn hz_da_composicao() -> Option<f64> {
        let mut t = DWM_TIMING_INFO { cbSize: size_of::<DWM_TIMING_INFO>() as u32, ..Default::default() };
        unsafe { DwmGetCompositionTimingInfo(HWND::default(), &mut t).ok()? };
        (t.rateRefresh.uiDenominator > 0).then(|| f64::from(t.rateRefresh.uiNumerator) / f64::from(t.rateRefresh.uiDenominator))
    }
}

#[cfg(windows)]
pub use windows_impl::*;

#[cfg(all(test, windows))]
mod neste_pc {
    use super::*;

    /// Troca a taxa da tela por 3 s e mostra a taxa de cada tela antes, durante e depois:
    /// `cargo test --lib -- --ignored troca_a_taxa_da_tela --nocapture`.
    #[test]
    #[ignore = "troca a taxa do monitor por 3 s"]
    fn troca_a_taxa_da_tela() {
        let mostrar = |quando: &str| println!("{quando}: telas {:?}; composição do Windows {:?}", telas(), hz_da_composicao());
        mostrar("antes");
        // A tela numa taxa que não é múltipla de 60 (a do jogo neste PC, 144 Hz).
        let (nome, alvo) = telas()
            .into_iter()
            .find_map(|(nome, _)| {
                let d: Vec<u16> = nome.encode_utf16().chain([0]).collect();
                let (l, a, hz) = atual(&d)?;
                taxa_para_tv(&taxas_aceitas(&d, l, a), hz).map(|alvo| (d, alvo))
            })
            .expect("uma tela fora de múltiplo de 60");
        println!("trocando {} para {alvo} Hz", String::from_utf16_lossy(&nome[..nome.len() - 1]));
        {
            let _taxa = trocar_taxa(&nome, alvo).expect("troca");
            std::thread::sleep(std::time::Duration::from_secs(3));
            mostrar("trocada");
            println!("modo da tela trocada: {:?}", atual(&nome));
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
        mostrar("depois");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiplas_de_60() {
        for hz in [60, 59, 120, 119, 180, 240, 239, 360] {
            assert!(multipla_de_60(hz), "{hz}");
        }
        for hz in [50, 75, 100, 144, 165, 170, 200] {
            assert!(!multipla_de_60(hz), "{hz}");
        }
    }

    #[test]
    fn maior_multipla_de_60_que_o_monitor_aceita() {
        // Este PC: 144 Hz vai para 120 Hz.
        assert_eq!(taxa_para_tv(&[50, 59, 60, 75, 99, 100, 119, 120, 144], 144), Some(120));
        assert_eq!(taxa_para_tv(&[60, 120, 144, 165], 165), Some(120));
        assert_eq!(taxa_para_tv(&[50, 60, 75], 75), Some(60));
        // Já múltipla de 60: fica como está.
        assert_eq!(taxa_para_tv(&[60, 120, 144, 240], 240), None);
        assert_eq!(taxa_para_tv(&[60, 120], 120), None);
        assert_eq!(taxa_para_tv(&[59, 60], 59), None);
        // Só 59,94 (o Windows mostra 59): serve.
        assert_eq!(taxa_para_tv(&[59, 75], 75), Some(59));
        assert_eq!(taxa_para_tv(&[75, 144], 144), None, "o monitor não aceita nenhuma");
    }

    #[test]
    fn tv_no_mesmo_passo_do_monitor() {
        assert!((hz_da_tv(119.98) - 59.99).abs() < 1e-9);
        assert!((hz_da_tv(60.0) - 60.0).abs() < 1e-9);
        assert!((hz_da_tv(59.94) - 59.94).abs() < 1e-9);
        // A medida que deu listras na TV: 144 Hz viraria 72 Hz. Fica em 60 Hz.
        assert_eq!(hz_da_tv(144.0009), 60.0);
        assert_eq!(hz_da_tv(75.0), 60.0);
    }
}
