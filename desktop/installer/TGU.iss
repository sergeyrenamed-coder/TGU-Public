#include "generated\vendor.iss"
#define PacketDir "{userappdata}\com.rnmdteam.tgu.desktop\dpi\flowseal-2.0.0"
[Setup]
AppId=com.rnmdteam.tgu.desktop
AppName=TGU Desktop
AppPublisher=RNMDTEAM
AppVersion=0.4.5
VersionInfoVersion=0.4.5.0
DefaultDirName={localappdata}\Programs\TGU Desktop
PrivilegesRequired=lowest
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
MinVersion=10.0
DisableProgramGroupPage=yes
DisableDirPage=yes
UsePreviousAppDir=no
DisableReadyPage=no
UninstallDisplayIcon={app}\tgu-desktop.exe
SetupIconFile=..\src-tauri\icons\icon.ico
WizardStyle=modern
Compression=lzma2
SolidCompression=yes
OutputDir=out
OutputBaseFilename=TGU-Desktop-0.4.5-Setup-x64
CloseApplications=yes
RestartApplications=no
AllowCancelDuringInstall=yes
[Languages]
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"
[Types]
Name: "full"; Description: "TGU Desktop с профилями Flowseal"
Name: "minimal"; Description: "Только TGU Desktop"
Name: "custom"; Description: "Выборочная установка"; Flags: iscustom
[Components]
Name: "client"; Description: "TGU Desktop и системные компоненты DPI Lab"; Types: full minimal custom; Flags: fixed
Name: "packet"; Description: "Flowseal 2.0.0 для Packet Lab · загрузка с GitHub"; Types: full
[Tasks]
Name: "desktopicon"; Description: "Создать ярлык на рабочем столе"
[Dirs]
Name: "{userappdata}\com.rnmdteam.tgu.desktop"; Flags: uninsneveruninstall
[Files]
Source: "..\dpi-lab-portable\tgu-desktop.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\dpi-lab-portable\dpi\windows\*"; DestDir: "{app}\dpi\windows"; Flags: ignoreversion
Source: "..\dpi-lab-portable\licenses\*"; DestDir: "{app}\licenses"; Flags: ignoreversion recursesubdirs
Source: "..\docs\WINDOWS_DPI_LAB.md"; DestDir: "{app}\docs"; Flags: ignoreversion
Source: "generated\packet\*"; DestDir: "{#PacketDir}"; Components: packet; Flags: ignoreversion recursesubdirs
Source: "{tmp}\winws2.exe"; DestDir: "{#PacketDir}\bin"; Components: packet; Flags: external ignoreversion
Source: "{tmp}\cygwin1.dll"; DestDir: "{#PacketDir}\bin"; Components: packet; Flags: external ignoreversion
Source: "{tmp}\WinDivert.dll"; DestDir: "{#PacketDir}\bin"; Components: packet; Flags: external ignoreversion
Source: "{tmp}\WinDivert64.sys"; DestDir: "{#PacketDir}\bin"; Components: packet; Flags: external ignoreversion
[Icons]
Name: "{userprograms}\TGU Desktop"; Filename: "{app}\tgu-desktop.exe"; WorkingDir: "{app}"
Name: "{userdesktop}\TGU Desktop"; Filename: "{app}\tgu-desktop.exe"; WorkingDir: "{app}"; Tasks: desktopicon
[Run]
Filename: "{app}\tgu-desktop.exe"; Description: "Открыть TGU Desktop"; Flags: postinstall nowait skipifsilent unchecked
[Code]
var
  Downloads: TDownloadWizardPage;

procedure InitializeWizard;
begin
  Downloads := CreateDownloadPage('Компоненты Flowseal', 'Загрузка оригинальных файлов и проверка SHA-256', nil);
end;

procedure EnsureBinary(Name, Digest: String);
var
  Existing, Staged: String;
begin
  Existing := ExpandConstant('{#PacketDir}\bin\') + Name;
  Staged := ExpandConstant('{tmp}\') + Name;
  if FileExists(Existing) then
    if CompareText(GetSHA256OfFile(Existing), Digest) = 0 then
      if FileCopy(Existing, Staged, False) then
        if CompareText(GetSHA256OfFile(Staged), Digest) = 0 then
          exit;
  Downloads.Add('https://raw.githubusercontent.com/Flowseal/zapret-discord-youtube/{#VendorRev}/bin/' + Name, Name, Digest);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if not WizardIsComponentSelected('packet') then exit;
  Downloads.Clear;
  Downloads.Show;
  try
    try
      EnsureBinary('winws2.exe', '{#Hash0}');
      EnsureBinary('cygwin1.dll', '{#Hash1}');
      EnsureBinary('WinDivert.dll', '{#Hash2}');
      EnsureBinary('WinDivert64.sys', '{#Hash3}');
      Downloads.Download;
    except
      Result := 'Не удалось подготовить Flowseal. Проверь доступ к GitHub или выбери установку только TGU Desktop.' + #13#10 + GetExceptionMessage;
    end;
  finally
    Downloads.Hide;
  end;
end;
