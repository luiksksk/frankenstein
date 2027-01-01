# Compara duas versoes ou duas opcoes na mesma cena e diz: ganhou, perdeu ou nao da para saber.
#   medir-ab.ps1 -Plano plano.json    abre o jogo, na ordem A, B, B, A
#   medir-ab.ps1 -Plano plano.json -SoConferir    le o plano e diz o que faria, sem abrir nada
#   medir-ab.ps1 -Testar    testes da propria ferramenta, sem jogo
# O plano e explicado em LEIAME.md. Um plano com "logs" so analisa registros que ja existem.
param([string]$Plano,[switch]$SoConferir,[switch]$Testar)
$ErrorActionPreference='Stop'; $ci=[Globalization.CultureInfo]::InvariantCulture; $pt=[Globalization.CultureInfo]::GetCultureInfo('pt-BR'); $semBom=New-Object Text.UTF8Encoding $false

function Read-Opcoes($o){ $r=[ordered]@{}; if($o){ foreach($p in $o.PSObject.Properties){ if($p.Name -notmatch '^SUSPECT_NATIVE_[A-Z0-9_]+$'){ throw "opcao com nome estranho: $($p.Name)" }; if("$($p.Value)" -match '["%&|<>^\r\n]'){ throw "valor com sinal proibido em $($p.Name)" }; $r[$p.Name]="$($p.Value)" } }; $r }

function Read-Plano([string]$f){
 $p=[IO.File]::ReadAllText($f,$semBom) | ConvertFrom-Json
 foreach($k in 'nome','a','b'){ if(-not $p.$k){ throw "falta '$k' no plano" } }
 if($p.nome -notmatch '^[\w.-]+$'){ throw 'nome: so letras, numeros, ponto e traco' }
 $comum=Read-Opcoes $p.comum; if(-not $comum.Contains('SUSPECT_NATIVE_FRAME_RATE')){ $comum['SUSPECT_NATIVE_FRAME_RATE']='1000' }
 $lados=[ordered]@{}
 foreach($l in 'a','b'){ $x=$p.$l; if(-not $x.rotulo){ throw "falta 'rotulo' em $l" }; $o=[ordered]@{}; foreach($k in $comum.Keys){ $o[$k]=$comum[$k] }; $proprias=Read-Opcoes $x.opcoes; foreach($k in $proprias.Keys){ $o[$k]=$proprias[$k] }
  $lados[$l]=[pscustomobject]@{ rotulo="$($x.rotulo)"; pasta="$($x.pasta)"; opcoes=$o; prova=@($x.prova | Where-Object { $_ }); proibido=@($x.proibido | Where-Object { $_ }) } }
 if(-not $p.logs){ if(-not $p.cena){ throw "falta 'cena' no plano" }; foreach($l in 'a','b'){ if(-not $lados[$l].pasta){ throw "falta 'pasta' em $l" } }
  $iguais=($lados.a.pasta -eq $lados.b.pasta) -and ((($lados.a.opcoes.GetEnumerator() | ForEach-Object { "$($_.Key)=$($_.Value)" }) -join ';') -eq (($lados.b.opcoes.GetEnumerator() | ForEach-Object { "$($_.Key)=$($_.Value)" }) -join ';'))
  if($iguais -and -not $p.controle){ throw 'A e B sao iguais: nada seria comparado (para medir so a variacao, ponha "controle": true)' }
  # Uma opcao que so muda em um lado tem de provar que ligou.
  if($lados.a.pasta -eq $lados.b.pasta -and -not $iguais -and -not ($lados.a.prova+$lados.b.prova+$lados.a.proibido+$lados.b.proibido)){ throw 'a mesma versao com opcoes diferentes precisa de "prova" ou "proibido" em um dos lados: o texto do registro que mostra que a opcao ligou' } }
 [pscustomobject]@{ nome=$p.nome; cena="$($p.cena)"; voltas=[Math]::Max(1,[int]$p.voltas); lados=$lados; logs=$p.logs }
}

# As aberturas, na ordem A B B A, A B B A...
function Get-Ordem([int]$voltas){ foreach($i in 1..$voltas){ 'a','b','b','a' } }

# O que um registro diz, e por que ele nao serve (motivos vazio: serve).
function Read-Registro([string[]]$x,$lado,[string[]]$esperadas){
 $motivos=@(); $avisos=@(); $medidas=[ordered]@{}; $n=0
 foreach($k in ($x | Select-String 'scene: measure ([\w-]+): (\d+) frames in (\d+) ms')){ $g=$k.Matches[0].Groups; if([double]$g[3].Value -gt 0){ $medidas[$g[1].Value]=1000*[double]$g[2].Value/[double]$g[3].Value } }
 foreach($k in ($x | Select-String 'settings: (SUSPECT_NATIVE_\w+)=(\S*) is nothing')){ $g=$k.Matches[0].Groups; if($lado.opcoes.Contains($g[1].Value)){ $motivos+="o jogo recusou $($g[1].Value)=$($g[2].Value)" } }
 if(-not ($x | Select-String -SimpleMatch 'scene: finished' | Select-Object -First 1)){ $motivos+='a cena nao chegou ao fim' }
 foreach($m in $esperadas){ if(-not $medidas.Contains($m)){ $motivos+="falta a medida $m" } }; if($medidas.Count -eq 0){ $motivos+='nenhuma medida' }
 foreach($r in $lado.prova){ if(-not ($x | Select-String $r | Select-Object -First 1)){ $motivos+="a opcao nao ligou: o registro nao tem '$r'" } }
 foreach($r in $lado.proibido){ if($x | Select-String $r | Select-Object -First 1){ $motivos+="o registro tem o que nao devia: '$r'" } }
 $erros=@($x | Select-String '\sERROR\s|panicked|device removed').Count; if($erros){ $motivos+="$erros erros no registro" }
 # O limite de quadros: uma medida perto dele nao mostra ganho.
 $teto=0; $k=$x | Select-String 'it gets one every ([\d.]+)(ms|.s)\b' | Select-Object -Last 1; if($k){ $v=[double]::Parse($k.Matches[0].Groups[1].Value,$ci); if($k.Matches[0].Groups[2].Value -ne 'ms'){ $v/=1000 }; if($v -gt 0){ $teto=1000/$v } }
 if($teto -gt 0 -and $teto -lt 200){ foreach($m in @($medidas.Keys)){ if($medidas[$m] -ge 0.8*$teto){ $motivos+=("limite de {0:n0} FPS ligado e {1} perto dele" -f $teto,$m); break } } }
 $mem=@($x | Select-String "card's own in use (\d+) MB" | ForEach-Object { [int]$_.Matches[0].Groups[1].Value }); $vram=if($mem){ ($mem | Measure-Object -Maximum).Maximum } else { 0 }
 [pscustomobject]@{ medidas=$medidas; motivos=$motivos; avisos=$avisos; vram=$vram; teto=$teto }
}

# dia-1 e dia-2 sao a mesma cena: uma abertura conta uma vez, pela media.
function Get-Cenas($medidas){ $g=[ordered]@{}; foreach($m in $medidas.Keys){ $c=$m -replace '-\d+$',''; if(-not $g.Contains($c)){ $g[$c]=@() }; $g[$c]+=$medidas[$m] }; $r=[ordered]@{}; foreach($c in $g.Keys){ $r[$c]=($g[$c] | Measure-Object -Average).Average }; $r }

# O veredito de uma cena. So ha diferenca se as aberturas de um lado ficam todas acima das do outro e o vao passa da variacao entre iguais.
# Com menos de quatro de cada lado isso ainda acontece por acaso (2 contra 2: uma vez em tres so pela ordem), entao e "parece".
function Get-Veredito([double[]]$a,[double[]]$b){
 $ma=$a | Measure-Object -Average -Minimum -Maximum; $mb=$b | Measure-Object -Average -Minimum -Maximum; $dif=$mb.Average-$ma.Average; $pc=100*$dif/$ma.Average; $var=[Math]::Max($ma.Maximum-$ma.Minimum,$mb.Maximum-$mb.Minimum)
 $texto='nao da para saber'; if($a.Count -ge 2 -and $b.Count -ge 2){ $separados=($mb.Minimum -gt $ma.Maximum) -or ($mb.Maximum -lt $ma.Minimum); if($separados -and [Math]::Abs($dif) -gt $var -and [Math]::Abs($pc) -ge 1){ $certo=[Math]::Min($a.Count,$b.Count) -ge 4; $texto=if($dif -gt 0){ if($certo){'ganhou'}else{'parece que ganhou'} } else { if($certo){'perdeu'}else{'parece que perdeu'} } } }
 [pscustomobject]@{ a=$ma.Average; b=$mb.Average; dif=$dif; pc=$pc; variacao=$var; veredito=$texto }
}

function Get-Tabela($p,$aberturas){
 $ok=@($aberturas | Where-Object { -not $_.motivos.Count }); $o=@("## $($p.nome)",'',"A: $($p.lados.a.rotulo). B: $($p.lados.b.rotulo).",'')
 $cenas=@($ok | ForEach-Object { (Get-Cenas $_.medidas).Keys } | Select-Object -Unique); $linhas=@()
 foreach($c in $cenas){ $a=@($ok | Where-Object lado -eq 'a' | ForEach-Object { (Get-Cenas $_.medidas)[$c] } | Where-Object { $_ }); $b=@($ok | Where-Object lado -eq 'b' | ForEach-Object { (Get-Cenas $_.medidas)[$c] } | Where-Object { $_ }); if(-not $a -or -not $b){ continue }
  $v=Get-Veredito $a $b; $linhas+=[string]::Format($pt,'| {0} | {1:n1} | {2:n1} | {3:+0.0;-0.0;0.0} ({4:+0.0;-0.0;0.0}%) | {5:n1} | {6} |',$c,$v.a,$v.b,$v.dif,$v.pc,$v.variacao,$v.veredito) }
 if($linhas){ $o+='| Cena | A, FPS | B, FPS | Diferenca | Variacao entre iguais | Veredito |','|---|---|---|---|---|---|'; $o+=$linhas } else { $o+='**Nenhuma comparacao: faltam aberturas que sirvam dos dois lados.**' }
 $na=@($ok | Where-Object lado -eq 'a').Count; $nb=@($ok | Where-Object lado -eq 'b').Count; $o+='',"Aberturas que contaram: $na de A e $nb de B. $(if([Math]::Min($na,$nb) -lt 4){'Com menos de 4 de cada lado, o maximo que se pode dizer e "parece".'})"
 $va=@($ok | Where-Object { $_.lado -eq 'a' -and $_.vram } | ForEach-Object vram); $vb=@($ok | Where-Object { $_.lado -eq 'b' -and $_.vram } | ForEach-Object vram); if($va -and $vb){ $o+="Memoria da placa, maior valor: A $(($va | Measure-Object -Maximum).Maximum) MB, B $(($vb | Measure-Object -Maximum).Maximum) MB." }
 $fora=@($aberturas | Where-Object { $_.motivos.Count }); if($fora){ $o+='','**Aberturas que nao contaram:**'; foreach($f in $fora){ $o+="- $($f.nome) ($($f.lado.ToUpper())): $($f.motivos -join '; ')" } }
 $o
}

function Test-Tudo {
 $script:falhas=0; function Assert($nome,$ok){ if($ok){ "ok     $nome" } else { $script:falhas++; "FALHOU $nome" } }
 $lado=[pscustomobject]@{ opcoes=[ordered]@{'SUSPECT_NATIVE_FRAME_RATE'='unlimited'}; prova=@('recorded in 4 parts'); proibido=@() }; $livre=[pscustomobject]@{ opcoes=[ordered]@{'SUSPECT_NATIVE_FRAME_RATE'='1000'}; prova=@(); proibido=@() }
 $bom=@('scene: measure dia-1: 500 frames in 20000 ms, 25.0 a second','scene: measure dia-2: 540 frames in 20000 ms',"card memory: the card's own in use 6411 MB of a budget",'PC renderer: the engine wants a frame every 33333 microseconds; it gets one every 1ms','scene: finished')
 $r=Read-Registro $bom $livre @('dia-1','dia-2'); Assert 'registro bom serve' ($r.motivos.Count -eq 0 -and $r.vram -eq 6411 -and $r.medidas['dia-1'] -eq 25); Assert 'dia-1 e dia-2 viram uma cena' ((Get-Cenas $r.medidas)['dia'] -eq 26)
 $r=Read-Registro ($bom+'WARN settings: SUSPECT_NATIVE_FRAME_RATE=unlimited is nothing frame_rate can be; the file counts') $lado @('dia-1'); Assert 'opcao recusada nao serve' (($r.motivos -join ' ') -match 'recusou SUSPECT_NATIVE_FRAME_RATE'); Assert 'opcao que nao ligou nao serve' (($r.motivos -join ' ') -match 'nao ligou')
 $r=Read-Registro ($bom+'x recorded in 4 parts now') $lado @('dia-1'); Assert 'opcao provada serve' ($r.motivos.Count -eq 0)
 $r=Read-Registro ($bom -replace 'one every 1ms','one every 33.333333ms') $livre @('dia-1'); Assert 'medida perto do limite de 30 nao serve' (($r.motivos -join ' ') -match 'limite de 30')
 $r=Read-Registro ($bom | Where-Object { $_ -notmatch 'finished|dia-2' }) $livre @('dia-1','dia-2'); Assert 'cena cortada nao serve' ($r.motivos.Count -eq 2)
 $r=Read-Registro ($bom+'2027  ERROR suspect: x') $livre @('dia-1'); Assert 'erro no registro nao serve' (($r.motivos -join ' ') -match '1 erros')
 Assert 'ordem A B B A' (((Get-Ordem 2) -join '') -eq 'abbaabba')
 Assert 'uma abertura de cada nao diz nada' ((Get-Veredito @(23.2) @(28.4)).veredito -eq 'nao da para saber')
 Assert 'o falso ganho de 31/12 nao passa' ((Get-Veredito @(23.2,27.5) @(28.4,27.7)).veredito -eq 'nao da para saber')
 Assert 'dois de cada so parece' ((Get-Veredito @(20,20.2) @(22,22.1)).veredito -eq 'parece que ganhou'); Assert 'quatro de cada ganhou' ((Get-Veredito @(20,20.2,20.1,20) @(22,22.1,22,21.9)).veredito -eq 'ganhou'); Assert 'quatro de cada perdeu' ((Get-Veredito @(22,22.1,22,21.9) @(20,20.2,20.1,20)).veredito -eq 'perdeu')
 Assert 'menos de 1% nao conta' ((Get-Veredito @(100,100.1,100,100.1) @(100.5,100.6,100.5,100.6)).veredito -eq 'nao da para saber')
 $d=Join-Path ([IO.Path]::GetTempPath()) "medir-ab-$PID.json"; function Recusa($texto,$nome,$por){ [IO.File]::WriteAllText($d,$texto,$semBom); $e=''; try { [void](Read-Plano $d) } catch { $e=$_.Exception.Message }; Assert $nome ($e -match $por) }
 try {
  Recusa '{"nome":"x","cena":"c.txt","a":{"rotulo":"A","pasta":"m"},"b":{"rotulo":"B","pasta":"m"}}' 'plano com lados iguais e recusado' 'iguais'
  Recusa '{"nome":"x","cena":"c.txt","a":{"rotulo":"A","pasta":"m"},"b":{"rotulo":"B","pasta":"m","opcoes":{"SUSPECT_NATIVE_X":"1"}}}' 'opcao sem prova e recusada' 'prova'
  Recusa '{"nome":"x","cena":"c.txt","a":{"rotulo":"A","pasta":"m"},"b":{"rotulo":"B","pasta":"n","opcoes":{"SUSPECT_NATIVE_X":"1&calc"}}}' 'valor perigoso e recusado' 'proibido'
  [IO.File]::WriteAllText($d,'{"nome":"x","cena":"c.txt","comum":{"SUSPECT_NATIVE_Y":"2"},"a":{"rotulo":"A","pasta":"m"},"b":{"rotulo":"B","pasta":"m","opcoes":{"SUSPECT_NATIVE_X":"1","SUSPECT_NATIVE_Y":"3"},"prova":"liga"}}',$semBom); $p=Read-Plano $d; Assert 'nenhuma opcao se perde' ($p.lados.b.opcoes.Count -eq 3 -and $p.lados.b.opcoes['SUSPECT_NATIVE_Y'] -eq '3' -and $p.lados.a.opcoes['SUSPECT_NATIVE_Y'] -eq '2' -and $p.lados.a.opcoes['SUSPECT_NATIVE_FRAME_RATE'] -eq '1000')
 } finally { Remove-Item $d -ErrorAction SilentlyContinue }
 if($script:falhas){ "$($script:falhas) falhas"; exit 1 } else { 'todos passaram' }
}

if($Testar){ Test-Tudo; return }
if(-not $Plano){ throw 'diga o -Plano, ou use -Testar' }
$p=Read-Plano (Resolve-Path $Plano).Path; $Raiz="$HOME\frankenstein-teste"; $res="$Raiz\resultados"; New-Item -ItemType Directory -Force $res | Out-Null; $aberturas=@()

if($p.logs){ foreach($l in 'a','b'){ $i=0; foreach($f in @($p.logs.$l)){ $i++; $c=if([IO.Path]::IsPathRooted($f)){ $f } else { "$Raiz\$f" }; $r=Read-Registro ([IO.File]::ReadAllLines($c,$semBom)) $p.lados[$l] @(); $aberturas+=[pscustomobject]@{ nome="$($l.ToUpper())$i"; lado=$l; medidas=$r.medidas; motivos=$r.motivos; vram=$r.vram } } } }
else {
 $cena=if([IO.Path]::IsPathRooted($p.cena)){ $p.cena } else { Join-Path $PSScriptRoot $p.cena }; $esperadas=@(Get-Content $cena | Select-String '^\s*measure\s+(\S+)' | ForEach-Object { $_.Matches[0].Groups[1].Value }); if(-not $esperadas){ throw 'a cena nao mede nada' }
 foreach($l in 'a','b'){ $m="$Raiz\$($p.lados[$l].pasta)"; if($p.lados[$l].pasta -match '\.\.|[:\\/]'){ throw 'pasta: so o nome, dentro da pasta de testes' }; foreach($f in 'frankenstein.exe','medir.cmd','dados'){ if(-not (Test-Path "$m\$f")){ throw "falta $f em $($p.lados[$l].pasta)" } }; "$($l.ToUpper()): $($p.lados[$l].rotulo), exe $((Get-FileHash "$m\frankenstein.exe").Hash.Substring(0,12))"; $p.lados[$l].opcoes.GetEnumerator() | ForEach-Object { "   $($_.Key)=$($_.Value)" } }
 if(-not (Test-Path "$Raiz\saves-iguais")){ throw 'falta a pasta saves-iguais' }; $ordem=@(Get-Ordem $p.voltas); "$($ordem.Count) aberturas: $($ordem -join ' ')  medidas: $($esperadas -join ', ')"; if($SoConferir){ 'so conferi, nada foi aberto'; return }
 function Stop-Teste { Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith("$Raiz\",[StringComparison]::OrdinalIgnoreCase) } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue } }
 if(Get-Process frankenstein-game,frankenstein -ErrorAction SilentlyContinue){ throw 'ha um jogo aberto: nada foi iniciado' }; if(Get-Process cargo,rustc -ErrorAction SilentlyContinue){ throw 'ha uma compilacao rodando: ela estraga a medida' }
 Copy-Item $cena "$Raiz\cena.txt" -Force; $fila=New-Object Collections.Queue; $ordem | ForEach-Object { $fila.Enqueue($_) }; $conta=@{a=0;b=0}; $repetidas=@{a=0;b=0}
 try { while($fila.Count){ $l=$fila.Dequeue(); $conta[$l]++; $n="$($p.nome)-$($l.ToUpper())$($conta[$l])"; $m="$Raiz\$($p.lados[$l].pasta)"; "##### $n $(Get-Date -Format HH:mm)"
  robocopy "$Raiz\saves-iguais" "$m\dados\data" /MIR /NJH /NJS /NP /NFL /NDL | Out-Null; if($LASTEXITCODE -ge 8){ throw 'a copia dos saves falhou' }
  [IO.File]::WriteAllText("$m\extra.cmd",(($p.lados[$l].opcoes.GetEnumerator() | ForEach-Object { "set `"$($_.Key)=$($_.Value)`"" }) -join "`r`n")+"`r`n",[Text.Encoding]::ASCII); $ini=Get-Date
  powershell -NoProfile -ExecutionPolicy Bypass -File "$PSScriptRoot\rodar.ps1" -v $p.lados[$l].pasta -n $n | Select-String 'fechou|esgotado' | ForEach-Object Line; Stop-Teste; Start-Sleep 15
  $f=Get-ChildItem "$m\dados\logs" -Filter '*-native.log' | Where-Object LastWriteTime -gt $ini | Sort-Object LastWriteTime | Select-Object -Last 1
  if($f){ Copy-Item $f.FullName "$res\$n.log" -Force; $r=Read-Registro ([IO.File]::ReadAllLines($f.FullName,$semBom)) $p.lados[$l] $esperadas } else { $r=[pscustomobject]@{ medidas=[ordered]@{}; motivos=@('nao ha registro'); vram=0 } }
  # Shaders feitos durante a abertura deixam o jogo lento: ela nao conta, e e repetida uma vez.
  if(Get-ChildItem "$m\dados\logs" -Filter '*-preload-*.log' | Where-Object LastWriteTime -gt $ini){ $r.motivos+='shaders foram feitos nesta abertura'; if($repetidas[$l] -lt 1){ $repetidas[$l]++; $fila.Enqueue($l) } }
  $aberturas+=[pscustomobject]@{ nome=$n; lado=$l; medidas=$r.medidas; motivos=$r.motivos; vram=$r.vram }; if($r.motivos.Count){ "NAO CONTA: $($r.motivos -join '; ')" }; (Get-Cenas $r.medidas).GetEnumerator() | ForEach-Object { [string]::Format($pt,'  {0,-18} {1:n2} FPS',$_.Key,$_.Value) }
  if($r.motivos -match 'recusou|nao ligou'){ 'parei: o plano esta errado, e as outras aberturas dariam no mesmo'; break } } }
 finally { Stop-Teste; foreach($l in 'a','b'){ [IO.File]::WriteAllText("$Raiz\$($p.lados[$l].pasta)\extra.cmd","rem`r`n",[Text.Encoding]::ASCII) } }
}
$t=Get-Tabela $p $aberturas; $saida="$res\$($p.nome)-$(Get-Date -Format yyyyMMdd-HHmm).md"; [IO.File]::WriteAllText($saida,($t -join "`n")+"`n",$semBom); ''; $t; ''; "guardado em resultados\$([IO.Path]::GetFileName($saida))"