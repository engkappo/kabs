; Inno Setup script. Build the programs first (cargo build --release), then:
;   iscc /DAppVersion=0.1.0 installer\kabs.iss
#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif
#ifndef BinDir
  #define BinDir "..\target\release"
#endif

[Setup]
AppId={{7C0B5D1E-3C7A-4E5B-9B1B-6B0C6E2D4A91}
AppName=Kabs
AppVersion={#AppVersion}
AppPublisher=engkappo
AppPublisherURL=https://github.com/engkappo/kabs
DefaultDirName={autopf}\Kabs
DefaultGroupName=Kabs
DisableProgramGroupPage=yes
; Installs for the current user without administrator rights.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
ChangesAssociations=yes
LicenseFile=..\LICENSE
SetupIconFile=..\assets\kabs.ico
UninstallDisplayIcon={app}\kabs-gui.exe
OutputDir=..\dist
OutputBaseFilename=Kabs-{#AppVersion}-windows-setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "associate"; Description: "Open .kabs files with Kabs"
Name: "contextmenu"; Description: "Add Kabs to the right-click menu"
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked

[Files]
Source: "{#BinDir}\kabs-gui.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#BinDir}\kabs.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"
Source: "..\THIRD-PARTY.md"; DestDir: "{app}"

[Icons]
Name: "{autoprograms}\Kabs"; Filename: "{app}\kabs-gui.exe"
Name: "{autodesktop}\Kabs"; Filename: "{app}\kabs-gui.exe"; Tasks: desktopicon
; "Send to" hands every selected file to one window.
Name: "{usersendto}\Kabs archive"; Filename: "{app}\kabs-gui.exe"; Parameters: "--compress"; Tasks: contextmenu

[Registry]
Root: HKA; Subkey: "Software\Classes\.kabs"; ValueType: string; ValueData: "Kabs.Archive"; Flags: uninsdeletevalue uninsdeletekeyifempty; Tasks: associate
Root: HKA; Subkey: "Software\Classes\Kabs.Archive"; ValueType: string; ValueData: "Kabs archive"; Flags: uninsdeletekey; Tasks: associate
Root: HKA; Subkey: "Software\Classes\Kabs.Archive\DefaultIcon"; ValueType: string; ValueData: "{app}\kabs-gui.exe,0"; Tasks: associate
Root: HKA; Subkey: "Software\Classes\Kabs.Archive\shell\open\command"; ValueType: string; ValueData: """{app}\kabs-gui.exe"" ""%1"""; Tasks: associate

Root: HKA; Subkey: "Software\Classes\*\shell\KabsCompress"; ValueType: string; ValueData: "Compress with Kabs"; Flags: uninsdeletekey; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\*\shell\KabsCompress"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\kabs-gui.exe"; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\*\shell\KabsCompress\command"; ValueType: string; ValueData: """{app}\kabs-gui.exe"" --compress ""%1"""; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\Directory\shell\KabsCompress"; ValueType: string; ValueData: "Compress with Kabs"; Flags: uninsdeletekey; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\Directory\shell\KabsCompress"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\kabs-gui.exe"; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\Directory\shell\KabsCompress\command"; ValueType: string; ValueData: """{app}\kabs-gui.exe"" --compress ""%1"""; Tasks: contextmenu

#define ExtractHere(str Ext) \
  'Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\' + Ext + '\shell\KabsExtract"; ValueType: string; ValueData: "Extract here with Kabs"; Flags: uninsdeletekey; Tasks: contextmenu' + NewLine + \
  'Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\' + Ext + '\shell\KabsExtract\command"; ValueType: string; ValueData: """{app}\kabs-gui.exe"" --extract-here ""%1"""; Tasks: contextmenu'
#emit ExtractHere(".kabs")
#emit ExtractHere(".zip")
#emit ExtractHere(".7z")
#emit ExtractHere(".rar")
#emit ExtractHere(".tar")
#emit ExtractHere(".gz")
#emit ExtractHere(".xz")
#emit ExtractHere(".zst")

[Run]
Filename: "{app}\kabs-gui.exe"; Description: "Start Kabs"; Flags: nowait postinstall skipifsilent
