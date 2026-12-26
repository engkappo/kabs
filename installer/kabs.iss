; Inno Setup script. Build the programs first (cargo build --release), then:
;   iscc /DAppVersion=0.3.0 installer\kabs.iss
#ifndef AppVersion
  #define AppVersion "0.3.0"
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
; Installs into Program Files. Someone without administrator rights can still
; choose "install for me only".
PrivilegesRequired=admin
PrivilegesRequiredOverridesAllowed=dialog
; Do not stay a per-user install just because an earlier version was one.
UsePreviousPrivileges=no
; "Send to" below belongs to whoever runs the setup, which is intended.
UsedUserAreasWarning=no
; Explorer holds the menu DLL; it is renamed out of the way instead (see [Code]).
CloseApplicationsFilter=*.exe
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
english.SendToName=Kabs archive
english.Associate=Open .kabs files with Kabs
english.ContextMenu=Add Kabs to the right-click menu
#if HaveArabic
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
; The right-click submenu.
Source: "{#BinDir}\kabs_shell.dll"; DestDir: "{app}"; Flags: ignoreversion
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

; The "Kabs" submenu on files and folders.
#define MenuId "{{B41AA692-1BDF-4503-90A9-6CBB39DAB603}"
Root: HKA; Subkey: "Software\Classes\CLSID\{#MenuId}"; ValueType: string; ValueData: "Kabs right-click menu"; Flags: uninsdeletekey; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\CLSID\{#MenuId}\InprocServer32"; ValueType: string; ValueData: "{app}\kabs_shell.dll"; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\CLSID\{#MenuId}\InprocServer32"; ValueType: string; ValueName: "ThreadingModel"; ValueData: "Apartment"; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\*\shellex\ContextMenuHandlers\Kabs"; ValueType: string; ValueData: "{#MenuId}"; Flags: uninsdeletekey; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\Directory\shellex\ContextMenuHandlers\Kabs"; ValueType: string; ValueData: "{#MenuId}"; Flags: uninsdeletekey; Tasks: contextmenu

; The separate entries of 0.2.x, replaced by the submenu.
#define OldKey(str Key) \
  'Root: HKA; Subkey: "Software\Classes\' + Key + '"; ValueType: none; Flags: deletekey dontcreatekey'
#emit OldKey("*\shell\KabsCompress")
#emit OldKey("Directory\shell\KabsCompress")
#emit OldKey("SystemFileAssociations\.kabs\shell\KabsExtract")
#emit OldKey("SystemFileAssociations\.zip\shell\KabsExtract")
#emit OldKey("SystemFileAssociations\.7z\shell\KabsExtract")
#emit OldKey("SystemFileAssociations\.rar\shell\KabsExtract")
#emit OldKey("SystemFileAssociations\.tar\shell\KabsExtract")
#emit OldKey("SystemFileAssociations\.gz\shell\KabsExtract")
#emit OldKey("SystemFileAssociations\.xz\shell\KabsExtract")
#emit OldKey("SystemFileAssociations\.zst\shell\KabsExtract")

[Run]
Filename: "{app}\kabs-gui.exe"; Description: "Start Kabs"; Flags: nowait postinstall skipifsilent

[Code]
// Explorer keeps the menu DLL loaded. A loaded DLL cannot be overwritten or
// deleted, but it can be renamed, so move it out of the way.
procedure SetAsideMenu(const Folder: String);
var
  Dll, Old: String;
begin
  Dll := AddBackslash(Folder) + 'kabs_shell.dll';
  if not FileExists(Dll) then
    exit;
  if DeleteFile(Dll) then
    exit;
  Old := ExpandConstant('{%TEMP}') + '\kabs_shell-' +
    GetDateTimeString('yyyymmddhhnnss', #0, #0) + '.old';
  if not RenameFile(Dll, Old) then
    RenameFile(Dll, Dll + GetDateTimeString('.yyyymmddhhnnss', #0, #0) + '.old');
end;

// An earlier per-user copy would stay beside the one in Program Files, and its
// menu entries would win over the new ones.
procedure RemovePerUserCopy;
var
  Command: String;
  Code: Integer;
begin
  if not IsAdminInstallMode then
    exit;
  if RegQueryStringValue(HKCU,
    'Software\Microsoft\Windows\CurrentVersion\Uninstall\{7C0B5D1E-3C7A-4E5B-9B1B-6B0C6E2D4A91}_is1',
    'UninstallString', Command) then
    ExecAsOriginalUser(RemoveQuotes(Command), '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART', '',
      SW_HIDE, ewWaitUntilTerminated, Code);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  RemovePerUserCopy;
  SetAsideMenu(ExpandConstant('{app}'));
  Result := '';
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
    SetAsideMenu(ExpandConstant('{app}'));
end;
