; Inno Setup script. Build the programs first (cargo build --release), then:
;   iscc /DAppVersion=0.2.1 installer\kabs.iss
#ifndef AppVersion
  #define AppVersion "0.2.1"
#endif
#ifndef BinDir
  #define BinDir "..\target\release"
#endif

[Setup]
AppId={{7C0B5D1E-3C7A-4E5B-9B1B-6B0C6E2D4A91}
AppName=Kabs
AppVersion={#AppVersion}
AppPublisher=TechSense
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

; Older Inno Setup installations do not ship the Arabic translation.
#define HaveArabic FileExists(CompilerPath + "Languages\Arabic.isl")

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
#if HaveArabic
Name: "arabic"; MessagesFile: "compiler:Languages\Arabic.isl"
#endif

[CustomMessages]
english.CompressWith=Compress with Kabs
english.ExtractHere=Extract here with Kabs
english.SendToName=Kabs archive
english.Associate=Open .kabs files with Kabs
english.ContextMenu=Add Kabs to the right-click menu
#if HaveArabic
arabic.CompressWith=ضغط باستخدام كبس
arabic.ExtractHere=فك الضغط هنا باستخدام كبس
arabic.SendToName=أرشيف كبس
arabic.Associate=فتح ملفات .kabs باستخدام كبس
arabic.ContextMenu=إضافة كبس إلى قائمة الزر الأيمن
#endif

[Tasks]
Name: "associate"; Description: "{cm:Associate}"
Name: "contextmenu"; Description: "{cm:ContextMenu}"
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
Name: "{usersendto}\{cm:SendToName}"; Filename: "{app}\kabs-gui.exe"; Parameters: "--compress"; Tasks: contextmenu

[Registry]
Root: HKA; Subkey: "Software\Classes\.kabs"; ValueType: string; ValueData: "Kabs.Archive"; Flags: uninsdeletevalue uninsdeletekeyifempty; Tasks: associate
Root: HKA; Subkey: "Software\Classes\Kabs.Archive"; ValueType: string; ValueData: "Kabs archive"; Flags: uninsdeletekey; Tasks: associate
Root: HKA; Subkey: "Software\Classes\Kabs.Archive\DefaultIcon"; ValueType: string; ValueData: "{app}\kabs-gui.exe,0"; Tasks: associate
Root: HKA; Subkey: "Software\Classes\Kabs.Archive\shell\open\command"; ValueType: string; ValueData: """{app}\kabs-gui.exe"" ""%1"""; Tasks: associate

Root: HKA; Subkey: "Software\Classes\*\shell\KabsCompress"; ValueType: string; ValueData: "{cm:CompressWith}"; Flags: uninsdeletekey; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\*\shell\KabsCompress"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\kabs-gui.exe"; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\*\shell\KabsCompress\command"; ValueType: string; ValueData: """{app}\kabs-gui.exe"" --compress ""%1"""; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\Directory\shell\KabsCompress"; ValueType: string; ValueData: "{cm:CompressWith}"; Flags: uninsdeletekey; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\Directory\shell\KabsCompress"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\kabs-gui.exe"; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\Directory\shell\KabsCompress\command"; ValueType: string; ValueData: """{app}\kabs-gui.exe"" --compress ""%1"""; Tasks: contextmenu

#define ExtractHere(str Ext) \
  'Root: HKA; Subkey: "Software\Classes\SystemFileAssociations\' + Ext + '\shell\KabsExtract"; ValueType: string; ValueData: "{cm:ExtractHere}"; Flags: uninsdeletekey; Tasks: contextmenu' + NewLine + \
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
