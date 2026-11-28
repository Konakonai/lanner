{
  lib,
  rustPlatform,
  pkg-config,
  wrapGAppsHook4,
  gtk4,
  libadwaita,
  sqlite,
  desktop-file-utils,
  appstream,
}:

rustPlatform.buildRustPackage {
  pname = "lanner";
  inherit ((lib.importTOML ../Cargo.toml).package) version;

  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../build.rs
      ../src
      ../po
      ../data
      ../tests
    ];
  };
  cargoLock.lockFile = ../Cargo.lock;

  strictDeps = true;
  __structuredAttrs = true;

  nativeBuildInputs = [
    pkg-config
    wrapGAppsHook4
  ];
  # nixpkgs links libsqlite3-sys against the system SQLite even with
  # rusqlite's `bundled` feature.
  buildInputs = [
    gtk4
    libadwaita
    sqlite
  ];

  postInstall = ''
    install -Dm644 data/io.github.konakonai.Lanner.desktop -t "$out/share/applications"
    install -Dm644 data/io.github.konakonai.Lanner.metainfo.xml -t "$out/share/metainfo"
    install -Dm644 data/io.github.konakonai.Lanner.svg -t "$out/share/icons/hicolor/scalable/apps"
  '';

  doInstallCheck = true;
  nativeInstallCheckInputs = [
    desktop-file-utils
    appstream
  ];
  installCheckPhase = ''
    runHook preInstallCheck
    desktop-file-validate "$out/share/applications/io.github.konakonai.Lanner.desktop"
    appstreamcli validate --no-net --explain "$out/share/metainfo/io.github.konakonai.Lanner.metainfo.xml"
    runHook postInstallCheck
  '';

  meta = {
    description = "Usage, cost and speed of AI coding agents";
    homepage = "https://github.com/Konakonai/lanner";
    changelog = "https://github.com/Konakonai/lanner/blob/main/CHANGELOG.md";
    license = lib.licenses.gpl3Plus;
    mainProgram = "lanner";
    platforms = lib.platforms.linux;
  };
}
