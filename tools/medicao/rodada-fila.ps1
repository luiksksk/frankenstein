$t="$HOME\frankenstein-teste"; $m="$t\medir"; $ci=[Globalization.CultureInfo]::InvariantCulture
Copy-Item "$HOME\frankenstein-pecas\medir\frankenstein.exe" "$m\frankenstein.exe" -Force
function Stop-Teste { Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -like "$t\*" } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue } }
Stop-Teste
$v='set "SUSPECT_NATIVE_FSR_VERSION='; $f3=$v+'3.1.6"'
$f3='set "SUSPECT_NATIVE_FSR_VERSION=3.1.6"'; $n='set "SUSPECT_NATIVE_PC_RENDER_TIMES_NAMED=900"'
$f3="$f3`r`nset `"SUSPECT_NATIVE_PHASE_STATS=1`"`r`nset `"SUSPECT_NATIVE_SCENE=$t\cena-fila.txt`""
$q5="$f3`r`nset `"SUSPECT_NATIVE_SUBRENDER_WORKERS=5`""; $q6="$f3`r`nset `"SUSPECT_NATIVE_SUBRENDER_WORKERS=6`""
foreach($r in @("UMA1",$q6),@("DUAS1",$q5),@("UMA2",$q6),@("DUAS2",$q5)){
 [IO.File]::WriteAllText("$m\extra.cmd","rem $($r[0])`r`n$($r[1])`r`n",[Text.Encoding]::ASCII); Get-Content "$m\extra.cmd" | ForEach-Object { "extra: $_" }; $ini=Get-Date; "##### $($r[0])"
 $a=Start-Process powershell -WindowStyle Hidden -PassThru -ArgumentList "-NoProfile -ExecutionPolicy Bypass -File `"$t\amostra-cpu.ps1`" -pasta `"$m`" -saida `"$m\cpu-$($r[0]).csv`""
 powershell -NoProfile -ExecutionPolicy Bypass -File "$t\rodar.ps1" -v medir -n $r[0] | Select-String 'fechou|esgotado|ERROR|lost|finished' | ForEach-Object Line; Stop-Process -Id $a.Id -Force -ErrorAction SilentlyContinue; Stop-Teste; Start-Sleep 10
 $l=Get-ChildItem "$m\dados\logs" -Filter '*-native.log' | Where-Object LastWriteTime -gt $ini | Sort-Object LastWriteTime | Select-Object -Last 1; if(-not $l){ 'sem log'; continue }; Copy-Item $l.FullName "$m\$($r[0]).log" -Force
 $x=Get-Content $l.FullName -Encoding UTF8; $x | Select-String 'recording threads: \d|targets and depth rest|the title keeps its' | ForEach-Object { $_.Line.Substring(28) }; $x | Where-Object { $_ -match "card's time per frame" } | Select-Object -Last 1 | ForEach-Object { [regex]::Match($_,'the compute queue worked [^,]*').Value }; $x | Select-String 'FSR: made|FSR: of the engine' | Select-Object -Last 2 | ForEach-Object { $_.Line.Substring(28) }
 foreach($k in ($x | Select-String 'scene: measure (\w+): (\d+) frames in (\d+) ms')){ $g=$k.Matches[0].Groups; $fim=[datetime]::Parse($k.Line.Substring(0,19),$ci); $a=$fim.AddMilliseconds(-[int]$g[3].Value+10000); $q=$x | Where-Object { $_ -match "card's time per frame" -and [datetime]::Parse($_.Substring(0,19),$ci) -ge $a -and [datetime]::Parse($_.Substring(0,19),$ci) -le $fim }
  $w=$q | ForEach-Object { [double]::Parse([regex]::Match($_,'graphics queue worked ([\d.]+) ms').Groups[1].Value,$ci) }; $o=$q | ForEach-Object { [double]::Parse([regex]::Match($_,'\|\s*([\d.]+) ms \([\d.]+x\) lists of our own').Groups[1].Value,$ci) }
  "{0} {1,-7} fps={2:n2} placa={3:n2} ms ampliador={4:n3} ms ({5} rel.)" -f $r[0],$g[1].Value,(1000*[double]$g[2].Value/[double]$g[3].Value),($w|Measure-Object -Average).Average,($o|Measure-Object -Average).Average,@($q).Count } }
[IO.File]::WriteAllText("$m\extra.cmd","rem`r`n",[Text.Encoding]::ASCII)