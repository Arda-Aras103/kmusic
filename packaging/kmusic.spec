Name:           kmusic
Version:        0.1.1
Release:        1%{?dist}
Summary:        Lightweight native Rust YouTube Music desktop client for KDE Plasma

License:        MIT
URL:            https://github.com/Arda-Aras103/kmusic
Source0:        %{url}/archive/refs/tags/v%{version}.tar.gz

BuildRequires:  cargo
BuildRequires:  rust >= 1.80
BuildRequires:  pkgconfig(alsa)
BuildRequires:  pkgconfig(gl)
BuildRequires:  pkgconfig(libpulse)
BuildRequires:  pkgconfig(opus)
BuildRequires:  pkgconfig(wayland-client)
BuildRequires:  pkgconfig(xkbcommon)

Requires:       opus
Requires:       pulseaudio-libs
Recommends:     ffmpeg
Recommends:     yt-dlp
Suggests:       easyeffects

%description
Native Rust (egui/eframe) YouTube Music desktop client built for Fedora Linux
and KDE Plasma 6 (Wayland) with Tokyo Night theming, in-process symphonia +
libopus audio decoding, synced lyrics (LRCLIB), MPRIS2, PipeWire sink
awareness, and a Plasma 6 top-panel widget.

%prep
%autosetup -n %{name}-%{version}

%build
cargo build --release --locked

%install
install -Dm755 target/release/kmusic %{buildroot}%{_bindir}/kmusic
install -Dm644 LICENSE %{buildroot}%{_licensedir}/%{name}/LICENSE
install -Dm644 README.md %{buildroot}%{_docdir}/%{name}/README.md

%files
%license LICENSE
%doc README.md
%{_bindir}/kmusic

%changelog
* Wed Dec 30 2026 Arda Aras Cavdur <cavduraras103@gmail.com> - 0.1.1-1
- Lean default release with opt-in shazam and offline-export Cargo features
- Trimmed unused symphonia codecs and added Fedora/Wayland benchmarks
