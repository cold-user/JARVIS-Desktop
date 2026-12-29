# WiX 3.14.1, x64 Windows. Build only from a clean public payload.
param([Parameter(Mandatory)]$Payload,[Parameter(Mandatory)]$Wix,[Parameter(Mandatory)]$Out)
$ErrorActionPreference='Stop'
$groups=@(
 @('App','INSTALLDIR','','FD63423A-E7E2-4FF3-8CA0-D176299E873E'),
 @('Data','DataFolder','Data','F0E180A9-1380-49BA-AC96-7B7B37CFD0B3'),
 @('Models','ModelsFolder','Data\models','A051312F-7C27-4937-8E0C-198551679621'),
 @('Ai','AiFolder','Data\AI','5FEE34A4-D338-4327-998A-7B530C6F80F9'),
 @('Own','DataFolder','Data','D478C043-922E-4C69-900B-A75716E24BE5')
)
$lines=foreach($group in $groups){
 $id,$dir,$path,$guid=$group
 '<DirectoryRef Id="{0}"><Component Id="{1}" Guid="{2}" Win64="yes">' -f $dir,$id,$guid
 if($id -eq 'Own'){'<Condition>PROVIDER = "own"</Condition>'}
 if($id -eq 'Ai'){'<Condition>PROVIDER &lt;&gt; "own"</Condition>'}
 '<RegistryValue Root="HKCU" Key="Software\Snowfall Studios\JARVIS Desktop Beta" Name="{0}" Type="integer" Value="1" KeyPath="yes"/>' -f $id
 if($id -ne 'Own'){'<RemoveFolder Id="Remove{0}" On="uninstall"/>' -f $id}
 foreach($file in Get-ChildItem (Join-Path $Payload $path) -File){
    if($dir -eq 'DataFolder' -and (($file.Name -eq 'chat.txt') -ne ($id -eq 'Own'))){continue}
    $name=switch($file.Name){
      'JARVIS Beta.exe' {'AppExe'}
      'System Check.exe' {'CheckExe'}
      default {$id+'_'+($file.Name -replace '[^a-zA-Z0-9_]','_')}
    }
    '<File Id="{0}" Source="{1}"/>' -f $name,[System.Security.SecurityElement]::Escape($file.FullName)
 }
 '</Component></DirectoryRef>'
}
New-Item $Out -ItemType Directory -Force | Out-Null
@('<Include xmlns="http://schemas.microsoft.com/wix/2006/wi">',$lines,'</Include>')|Set-Content "$Out\Files.wxi" -Encoding utf8
& "$Wix\candle.exe" -nologo -arch x64 "-I$Out" "-dPayload=$Payload" -out "$Out\Setup.wixobj" "$PSScriptRoot\Setup.wxs"
if($LASTEXITCODE){throw 'WiX compile failed'}
& "$Wix\light.exe" -nologo -sice:ICE91 -ext WixUIExtension -ext WixUtilExtension -cultures:en-us -spdb -out "$Out\Setup.msi" "$Out\Setup.wixobj"
if($LASTEXITCODE){throw 'WiX link failed'}
