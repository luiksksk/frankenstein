# Como compilar

Precisa de Windows x64, Rust 1.98.1 e as ferramentas de C++ do Visual Studio. No PowerShell, na pasta do código:

```powershell
# 1. O motor (suspect_native.dll) e o programa que prepara os shaders
$env:SUSPECT_NATIVE_BUILD = 'v0.2.2'
$env:SUSPECT_NATIVE_BUILD_ID = 'v0.2.2'
$env:SUSPECT_NATIVE_NATIVE_USUAL = 'C:\pecas\usuais.bin'   # opcional
Push-Location native; cargo build --release -p suspect-native-maker; Pop-Location

# 2. O iniciador, com o motor dentro
$env:SUSPECT_NATIVE_NATIVE_DIR = 'C:\pecas'                # suspect_native.dll e suspect-native-maker.exe
$env:SUSPECT_NATIVE_NATIVE_LIST = 'C:\pecas\render.pipelines'
$env:SUSPECT_NATIVE_D3D12_DIR = 'C:\pecas\d3d12'           # D3D12Core.dll do Agility SDK da Microsoft
$env:SUSPECT_NATIVE_UPDATES = ''                           # dono/repositorio onde procurar atualizacoes; vazio: nunca procura
cargo build --release -p suspect-native
```

O resultado é `target\release\suspect-native.exe`. Na versão publicada ele se chama `frankenstein.exe`.

`render.pipelines` e `usuais.bin` são listas de números (nomes de programas e estados de desenho), sem código nem imagens do jogo. Elas estão no `pecas-para-compilar.zip` de cada lançamento.
