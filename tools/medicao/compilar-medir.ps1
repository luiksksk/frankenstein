$env:Path="$env:USERPROFILE\.cargo\bin;C:\Program Files\Git\cmd;$env:Path"; $p="$HOME\frankenstein-pecas"; $m="$p\medir"; New-Item -ItemType Directory -Force $m | Out-Null
$env:SUSPECT_NATIVE_BUILD='v0.2.8'; $env:SUSPECT_NATIVE_BUILD_ID='v0.2.8-medir'; $env:SUSPECT_NATIVE_NATIVE_USUAL="$p\usuais.bin"
cd "$HOME\frankenstein\native"
Get-ChildItem Env: | Where-Object Name -like 'SUSPECT*' | ForEach-Object { "$($_.Name)=$($_.Value)" }
$w=[Diagnostics.Stopwatch]::StartNew(); cmd /c "cargo build --locked --release -p suspect-native-maker 2>&1" | Out-File "$p\build-medir-motor.txt" -Encoding utf8; "motor $LASTEXITCODE em $([math]::Round($w.Elapsed.TotalMinutes,1)) min"; if($LASTEXITCODE){ Get-Content "$p\build-medir-motor.txt" | Select-String '^error' -Context 0,8 | Select-Object -First 5; exit 1 }
Copy-Item target\release\suspect_native.dll,target\release\suspect-native-maker.exe $m -Force
$env:SUSPECT_NATIVE_NATIVE_DIR=$m; $env:SUSPECT_NATIVE_NATIVE_LIST="$p\render.pipelines"; $env:SUSPECT_NATIVE_D3D12_DIR="$p\d3d12"; $env:SUSPECT_NATIVE_UPDATES=''
cd ..; $w.Restart(); cmd /c "cargo build --locked --release -p suspect-native 2>&1" | Out-File "$p\build-medir-iniciador.txt" -Encoding utf8; "iniciador $LASTEXITCODE em $([math]::Round($w.Elapsed.TotalMinutes,1)) min"; if($LASTEXITCODE){ exit 1 }
Copy-Item target\release\suspect-native.exe "$m\frankenstein.exe" -Force
