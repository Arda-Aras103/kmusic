%global debug_package %{nil}

Name:           vesper
Version:        0.1.1
Release:        2%{?dist}
Summary:        Lightweight native Rust YouTube Music desktop client for KDE Plasma

License:        MIT
URL:            https://github.com/Arda-Aras103/vesper
Source0:        %{name}-%{version}.tar.gz
Source1:        %{name}-%{version}-vendor.tar.xz

BuildRequires:  cargo
BuildRequires:  gcc
BuildRequires:  rust >= 1.80

Requires:       libxkbcommon
Requires:       mesa-libGL
Requires:       opus
Requires:       pulseaudio-libs
Requires:       libwayland-client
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
install -Dm755 target/release/vesper %{buildroot}%{_bindir}/vesper
install -Dm644 packaging/vesper.desktop %{buildroot}%{_datadir}/applications/vesper.desktop
install -Dm644 packaging/vesper.svg %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/vesper.svg
mkdir -p %{buildroot}%{_datadir}/plasma/plasmoids/org.kde.plasma.vesper
cp -a kde/org.kde.plasma.vesper/. %{buildroot}%{_datadir}/plasma/plasmoids/org.kde.plasma.vesper/

%files
%license LICENSE
%doc README.md
%{_bindir}/vesper
%{_datadir}/applications/vesper.desktop
%{_datadir}/icons/hicolor/scalable/apps/vesper.svg
%{_datadir}/plasma/plasmoids/org.kde.plasma.vesper/

%changelog
* Sat Jan 02 2027 Arda Aras Cavdur <cavduraras103@gmail.com> - 0.1.1-2
- Fix Fedora Wayland runtime dependency name (libwayland-client)

* Wed Dec 30 2026 Arda Aras Cavdur <cavduraras103@gmail.com> - 0.1.1-1
- Lean default release with opt-in track-id and offline-export Cargo features
- Trimmed unused symphonia codecs and added Fedora/Wayland benchmarks
- Added COPR offline vendored SRPM build and Plasma 6 widget packaging
