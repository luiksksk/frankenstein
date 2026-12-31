$ci=[Globalization.CultureInfo]::InvariantCulture; $t="$HOME\frankenstein-teste"
foreach($v in 'base-0.2.8','sondas'){ foreach($l in Get-ChildItem "$t\$v\dados\logs" -Filter '*-native.log' | Sort-Object LastWriteTime){
 $x=Get-Content $l.FullName -Encoding UTF8; $med=$x | Select-String 'scene: measure (\w+): (\d+) frames in (\d+) ms'; if(-not $med){ continue }
 foreach($m in $med){ $g=$m.Matches[0].Groups; $fim=[datetime]::Parse($m.Line.Substring(0,19),$ci); $ini=$fim.AddMilliseconds(-[int]$g[3].Value+10500)
  $r=$x | Where-Object { $_ -match "card's time per frame" -and [datetime]::Parse($_.Substring(0,19),$ci) -ge $ini -and [datetime]::Parse($_.Substring(0,19),$ci) -le $fim }
  $p=$r | ForEach-Object { $q=[regex]::Match($_,'\|\s*([\d.]+) ms \([\d.]+x\) cs=39f0e9aeb156a61c'); if($q.Success){ [double]::Parse($q.Groups[1].Value,$ci) } else { 0 } }
  $gq=$r | ForEach-Object { [double]::Parse([regex]::Match($_,'graphics queue worked ([\d.]+) ms').Groups[1].Value,$ci) }
  "{0,-11} {1} {2,-6} fps={3:n2} quadros={4} sondas={5:n3} ms placa={6:n2} ms ({7} relatorios: {8})" -f $v,$l.Name.Substring(20,15),$g[1].Value,(1000*[double]$g[2].Value/[double]$g[3].Value),$g[2].Value,($p|Measure-Object -Average).Average,($gq|Measure-Object -Average).Average,@($r).Count,(($gq|ForEach-Object{$_.ToString($ci)}) -join '/') } } }