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
# Always install the native Kokoro voice, including its offline phonemizer data.
$voiceRoot=Join-Path $Payload 'Data\Voice'
if(!(Test-Path -LiteralPath $voiceRoot)){throw 'Bundled voice missing'}
$voiceComponents=[System.Collections.Generic.List[string]]::new()
function Add-VoiceDirectory([string]$path){
 $relative=[IO.Path]::GetRelativePath($voiceRoot,$path)
 $hash=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($relative))).Substring(0,24)
 $dir="VoiceDir_$hash"
 $component="VoiceComp_$hash"
 $name=[System.Security.SecurityElement]::Escape((Split-Path $path -Leaf))
 "<Directory Id=""$dir"" Name=""$name"">"
 $guid=[guid]::new([byte[]]([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes("JarvisVoice:"+$relative))[0..15]))
 "<Component Id=""$component"" Guid=""$guid"" Win64=""yes"">"
 "<RegistryValue Root=""HKCU"" Key=""Software\Snowfall Studios\JARVIS Desktop Beta"" Name=""$component"" Type=""integer"" Value=""1"" KeyPath=""yes""/>"
 "<RemoveFolder Id=""Remove_$dir"" On=""uninstall""/>"
 foreach($file in Get-ChildItem -LiteralPath $path -File){
   $fileId='VoiceFile_'+[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes([IO.Path]::GetRelativePath($voiceRoot,$file.FullName)))).Substring(0,24)
   '<File Id="{0}" Source="{1}"/>' -f $fileId,[System.Security.SecurityElement]::Escape($file.FullName)
 }
 '</Component>'
 $voiceComponents.Add($component)
 foreach($child in Get-ChildItem -LiteralPath $path -Directory){Add-VoiceDirectory $child.FullName}
 '</Directory>'
}
$lines+=@('<DirectoryRef Id="DataFolder">')
$lines+=@(Add-VoiceDirectory $voiceRoot)
$lines+=@('</DirectoryRef>','<ComponentGroup Id="VoiceComponents">')
$lines+=@($voiceComponents|ForEach-Object{'<ComponentRef Id="{0}"/>' -f $_})
$lines+='</ComponentGroup>'
New-Item $Out -ItemType Directory -Force | Out-Null
@('<Include xmlns="http://schemas.microsoft.com/wix/2006/wi">',$lines,'</Include>')|Set-Content "$Out\Files.wxi" -Encoding utf8
& "$Wix\candle.exe" -nologo -arch x64 "-I$Out" "-dPayload=$Payload" -out "$Out\Setup.wixobj" "$PSScriptRoot\Setup.wxs"
if($LASTEXITCODE){throw 'WiX compile failed'}
& "$Wix\light.exe" -nologo -sice:ICE91 -ext WixUIExtension -ext WixUtilExtension -cultures:en-us -spdb -out "$Out\Setup.msi" "$Out\Setup.wixobj"
if($LASTEXITCODE){throw 'WiX link failed'}
