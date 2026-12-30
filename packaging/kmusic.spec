%global debug_package %{nil}

Name:           kmusic
Version:        0.1.1
Release:        1%{?dist}
Summary:        Lightweight native Rust YouTube Music desktop client for KDE Plasma

License:        MIT
URL:            https://github.com/Arda-Aras103/kmusic
Source0:        %{name}-%{version}.tar.gz
Source1:        %{name}-%{version}-vendor.tar.xz

BuildRequires:  cargo
BuildRequires:  gcc
BuildRequires:  rust >= 1.80

Requires:       libxkbcommon
Requires:       mesa-libGL
Requires:       opus
Requires:       pulseaudio-libs
Requires:       wayland-libs-client
Recommends:     ffmpeg
Recommends:     yt-dlp
Suggests:       easyeffects

%description
Native Rust (egui/eframe) YouTube Music desktop client built for Fedora Linux
and KDE Plasma 6 (Wayland) with Tokyo Night theming, in-process symphonia +
libopus audio decoding, synced lyrics (LRCLIB), MPRIS2, PipeWire sink
awareness, and a Plasma 6 top-panel widget.

%prep
%autosetup -n %{name}-%{version} -a 1

%build
cargo build --release --offline --locked

%install
install -Dm755 target/release/kmusic %{buildroot}%{_bindir}/kmusic
install -Dm644 packaging/kmusic.desktop %{buildroot}%{_datadir}/applications/kmusic.desktop
install -Dm644 packaging/kmusic.svg %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/kmusic.svg
mkdir -p %{buildroot}%{_datadir}/plasma/plasmoids/org.kde.plasma.kmusic
cp -a kde/org.kde.plasma.kmusic/. %{buildroot}%{_datadir}/plasma/plasmoids/org.kde.plasma.kmusic/

%files
%license LICENSE
%doc README.md
%{_bindir}/kmusic
%{_datadir}/applications/kmusic.desktop
%{_datadir}/icons/hicolor/scalable/apps/kmusic.svg
%{_datadir}/plasma/plasmoids/org.kde.plasma.kmusic/

%changelog
* Wed Dec 30 2026 Arda Aras Cavdur <cavduraras103@gmail.com> - 0.1.1-1
- Lean default release with opt-in shazam and offline-export Cargo features
- Trimmed unused symphonia codecs and added Fedora/Wayland benchmarks
- Added COPR offline vendored SRPM build and Plasma 6 widget packaging
