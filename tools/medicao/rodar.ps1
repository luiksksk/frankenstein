param([string]$v,[string]$n)
$b="$HOME\frankenstein-teste\$v"; $ini=Get-Date
cmd /c "$b\medir.cmd"; "iniciador saiu com $LASTEXITCODE"
Remove-Item "$b\fotos-$n" -Recurse -ErrorAction SilentlyContinue
$t=[Diagnostics.Stopwatch]::StartNew(); $fim='tempo esgotado'
while($t.Elapsed.TotalMinutes -lt 14){ Start-Sleep 4
 $l=Get-ChildItem "$b\dados\logs" -Filter '*-native.log' | Where-Object { $_.LastWriteTime -gt $ini } | Sort-Object LastWriteTime | Select-Object -Last 1
 if(-not (Get-Process frankenstein-game -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$b*" })){ $fim='jogo fechou'; break } }
"$fim apos $([math]::Round($t.Elapsed.TotalMinutes,1)) min; log $($l.Name)"
if($fim -eq 'jogo fechou' -and (Test-Path "$b\fotos")){ Copy-Item "$b\fotos" "$b\fotos-$n" -Recurse }
if($l){ Select-String $l.FullName -Pattern 'scene:|ERROR|panicked|device removed' | Select-Object -Last 45 | ForEach-Object { $_.Line.Substring(0,[Math]::Min(260,$_.Line.Length)) } }