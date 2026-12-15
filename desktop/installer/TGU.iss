#define PacketDir "{userappdata}\com.rnmdteam.tgu.desktop\dpi\flowseal-2.0.0"
[Setup]
AppId=com.rnmdteam.tgu.desktop
AppName=TGU Desktop
AppPublisher=RNMDTEAM
AppVersion=0.4.7
VersionInfoVersion=0.4.7.0
DefaultDirName={autopf}\TGU Desktop
PrivilegesRequired=admin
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
WizardImageFile=generated\brand\welcome.bmp
WizardSmallImageFile=generated\brand\header.bmp
DisableWelcomePage=no
ShowLanguageDialog=no
Compression=lzma2
SolidCompression=yes
OutputDir=out
OutputBaseFilename=TGU-Desktop-0.4.7-Setup-x64
CloseApplications=yes
RestartApplications=no
AllowCancelDuringInstall=yes
[Languages]
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"
[Messages]
ru.WelcomeLabel1=Установка TGU Desktop
ru.WelcomeLabel2=RNMDTEAM%n%nУстановка приложения и встроенного компонента DPI. Все необходимые файлы уже включены в установщик.%n%nНажмите «Далее», чтобы продолжить.
ru.ReadyLabel1=Всё готово к установке TGU Desktop.
ru.ReadyLabel2a=Приложение и компонент DPI будут установлены автоматически.
ru.FinishedHeadingLabel=TGU Desktop установлен
ru.FinishedLabel=Установка завершена. TGU Desktop и DPI готовы к запуску.
[Tasks]
Name: "desktopicon"; Description: "Создать ярлык на рабочем столе"
[Dirs]
Name: "{userappdata}\com.rnmdteam.tgu.desktop"; Flags: uninsneveruninstall
[Files]
Source: "..\src-tauri\target\release\tgu-desktop.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\docs\WINDOWS_DPI_LAB.md"; DestDir: "{app}\docs"; Flags: ignoreversion
Source: "generated\packet\*"; DestDir: "{#PacketDir}"; Flags: ignoreversion recursesubdirs createallsubdirs
[Icons]
Name: "{userprograms}\TGU Desktop"; Filename: "{app}\tgu-desktop.exe"; WorkingDir: "{app}"
Name: "{userdesktop}\TGU Desktop"; Filename: "{app}\tgu-desktop.exe"; WorkingDir: "{app}"; Tasks: desktopicon
[Run]
Filename: "{app}\tgu-desktop.exe"; Description: "Открыть TGU Desktop"; Flags: postinstall nowait skipifsilent unchecked
[Code]
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  LegacyDir: String;
begin
  Result := '';
  LegacyDir := ExpandConstant('{localappdata}\Programs\TGU Desktop');
  { Never execute an uninstaller from a user-writable folder as administrator. }
  if FileExists(AddBackslash(LegacyDir) + 'tgu-desktop.exe') then
    Result := 'Обнаружена старая пользовательская версия TGU Desktop. Удалите её через параметры Windows, затем повторите установку.';
end;
