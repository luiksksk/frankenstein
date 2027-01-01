param([string]$pasta,[string]$saida)
# Uso da CPU a cada 5 s: do programa todo e das 3 threads mais ocupadas, em nucleos logicos.
$ant=@{}; $total=$null; $quando=$null
'hora;programa;t1;t2;t3' | Out-File $saida -Encoding ascii
while($true){ Start-Sleep 5
 $p=Get-Process frankenstein-game -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$pasta*" } | Sort-Object WorkingSet64 -Descending | Select-Object -First 1; if(-not $p){ $ant=@{}; $total=$null; continue }
 $agora=[DateTime]::UtcNow; $novo=@{}; try { foreach($h in $p.Threads){ try { $novo[$h.Id]=$h.TotalProcessorTime.TotalSeconds } catch {} }; $tt=$p.TotalProcessorTime.TotalSeconds } catch { continue }
 if($null -ne $total){ $s=($agora-$quando).TotalSeconds; $x=@($novo.Keys | Where-Object { $ant.ContainsKey($_) } | ForEach-Object { ($novo[$_]-$ant[$_])/$s } | Sort-Object -Descending | Select-Object -First 3); ('{0};{1:n3};{2:n3};{3:n3};{4:n3}' -f $agora.ToString('yyyy-MM-ddTHH:mm:ss'),(($tt-$total)/$s),$x[0],$x[1],$x[2]).Replace(',','.') | Add-Content $saida }
 $ant=$novo; $total=$tt; $quando=$agora }