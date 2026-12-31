param([string]$log,[string]$fotos,[string[]]$cenas=@('dia90','noite'),[string]$saida="$HOME\analise-shaders",[string]$separado='')
$ci=[Globalization.CultureInfo]::InvariantCulture; $u=New-Object Text.UTF8Encoding $false; New-Item -ItemType Directory -Force $saida | Out-Null
function Read-Tempos($arq,$cena){ $x=[IO.File]::ReadAllLines($arq); $h=@{}; $m=$x | Where-Object { $_ -match "scene: measure ${cena}: (\d+) frames in (\d+) ms" } | Select-Object -Last 1; if(-not $m){ return $h }
 $fim=[datetime]::Parse($m.Substring(0,19),$ci); $r=$x | Where-Object { $_ -match "card's time per frame" -and [datetime]::Parse($_.Substring(0,19),$ci) -le $fim } | Select-Object -Last 1
 foreach($k in [regex]::Matches(($r -split 'the compute queue')[0],'\|\s*([\d.]+) ms \(([\d.]+)x\) cs=([0-9a-f]{16})')){ $h[$k.Groups[3].Value]=[double]::Parse($k.Groups[1].Value,$ci) }; $h }
$todos=@{}
foreach($c in $cenas){ $t=Read-Tempos $log $c; $sep=if($separado){ Read-Tempos $separado $c }else{ @{} }; $i=0; $tot=0;$ind=0;$vaz=0
 foreach($q in [IO.File]::ReadLines("$fotos\$c-list.txt")){ $m=[regex]::Match($q,'^\d+\.\d+ (\w) \w+ cs=([0-9a-f]{16}) dispatch (.{0,40})'); if(-not $m.Success){ continue }; $i++; $h=$m.Groups[2].Value
  if(-not $todos.ContainsKey($h)){ $todos[$h]=@{} }; if(-not $todos[$h].ContainsKey($c)){ $todos[$h][$c]=[pscustomobject]@{ordem=$i;ch=0;ind=0;vaz=0;gr=0.0;ms=$t[$h];sep=$sep[$h]} }; $o=$todos[$h][$c]; $o.ch++; $tot++
  $a=[regex]::Match($q,'ARGS \[(\d+), (\d+), (\d+)'); $n=$null
  if($m.Groups[3].Value.StartsWith('at ')){ $o.ind++; $ind++; if($a.Success){ $n=[double]$a.Groups[1].Value*[double]$a.Groups[2].Value*[double]$a.Groups[3].Value; if($n -eq 0){ $o.vaz++; $vaz++ } } }
  else{ $d=[regex]::Match($m.Groups[3].Value,'^(\d+) (\d+) (\d+)'); if($d.Success){ $n=[double]$d.Groups[1].Value*[double]$d.Groups[2].Value*[double]$d.Groups[3].Value } }
  if($n){ $o.gr+=$n } }
 "${c}: $tot chamadas, $ind indiretas, $vaz vazias, $($t.Count) programas com tempo" }
$pub="$HOME\frankenstein\native\crates"; $nota=@{}
foreach($f in 'suspect-pc\src\render\joined.rs','suspect-pc\src\render\shorter\list.rs','suspect-pc\src\render\estimate.rs','suspect-pc\src\render\renewed.rs','suspect-pc\src\render\light.rs','suspect-pc\src\render\pipelines.rs','suspect-pack\src\loops.rs'){ if(Test-Path "$pub\$f"){ foreach($q in [IO.File]::ReadLines("$pub\$f")){ foreach($m in [regex]::Matches($q,'0x([0-9a-f]{4})_([0-9a-f]{4})_([0-9a-f]{4})_([0-9a-f]{4})')){ $h=-join $m.Groups[1..4].Value; $n=[IO.Path]::GetFileName($f); $p=[regex]::Match($q,'Role::(\w+)'); if($p.Success){ $n+=":$($p.Groups[1].Value)" }; $nota[$h]=(@(@($nota[$h])+$n) | Where-Object { $_ } | Select-Object -Unique) } } } }
$lin=foreach($h in $todos.Keys){ $o=[ordered]@{shader=$h}; foreach($c in $cenas){ $d=$todos[$h][$c]; foreach($k in 'ordem','ch','ind','vaz','gr','ms','sep'){ $z=""; if($d -and $null -ne $d.$k){ $z=$d.$k }; $o["${c}_$k"]=$z } }; $o.nota=@($nota[$h]) -join ' '; [pscustomobject]$o }
$ch=if($separado){'sep'}else{'ms'}; $lin=$lin | Sort-Object { $s=0.0; foreach($c in $cenas){ $v=$_."${c}_$ch"; if($v -is [double]){ $s+=$v } }; $s } -Descending
$cab='shader,'+(($cenas | ForEach-Object { "${_}_ordem,${_}_chamadas,${_}_indiretas,${_}_vazias,${_}_grupos,${_}_ms_corrido,${_}_ms_separado" }) -join ',')+',citado_em'
$csv=$lin | ForEach-Object { ($_.PSObject.Properties.Value | ForEach-Object { if($_ -is [double]){ $_.ToString('0.####',$ci) }else{ "$_" } }) -join ',' }
$nc=($cab -split ',').Count; $mal=@($csv | Where-Object { ($_ -split ',').Count -ne $nc }).Count; if($mal){ throw "$mal linhas com colunas a mais ou a menos" }
[IO.File]::WriteAllLines("$saida\shaders.csv",@($cab)+$csv,$u); "$(@($lin).Count) shaders em $saida\shaders.csv"