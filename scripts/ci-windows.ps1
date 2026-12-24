# Roda no CI, na raiz do projeto, depois do cargo build --release. Escreve proof/*.mp4, proof/diagnose e proof/report.md.
# As linhas "chave: valor" do relatório são lidas por scripts/ci.sh.
$ErrorActionPreference = 'Stop'
# A saída dos programas vem em UTF-8.
[Console]::OutputEncoding = [Text.Encoding]::UTF8

$cli = 'target/release/rewindeck-cli.exe'
$app = 'target/release/rewindeck.exe'
$report = 'proof/report.md'
New-Item -ItemType Directory -Force proof | Out-Null
Set-Content $report '# O que o CI do Windows mostrou'

function Write-Report([string[]] $lines) {
    Add-Content -Path $report -Value $lines
    $lines | Out-Host
}

# Roda, anota a saída no relatório e devolve o código de saída. As linhas ficam em $script:lines.
function Invoke-Logged([string] $title, [string] $program, [string[]] $arguments) {
    # Saída de erro de programa não é exceção do PowerShell: quem decide é o código de saída.
    $ErrorActionPreference = 'Continue'
    $output = @(& $program @arguments 2>&1 | ForEach-Object { "$_" })
    $code = $LASTEXITCODE
    $script:lines = $output
    Write-Report (@('', "## $title", '', "Saída $code", '', '```') + $output + '```')
    return $code
}

function Assert-Success([string] $title, [string] $program, [string[]] $arguments) {
    $code = Invoke-Logged $title $program $arguments
    if ($code -ne 0) { throw "$title saiu com $code" }
}

# "nome: funcionou", ou a primeira linha que explica por que não.
function Write-Verdict([string] $name, [int] $code, [string] $trouble = '^erro: ') {
    $reasons = @($script:lines | Where-Object { $_ -match $trouble }) + $(if ($code -ne 0) { "saída $code" })
    Write-Report @('', "${name}: $(if ($reasons) { $reasons[0] } else { 'funcionou' })")
}

# Get-WindowsFeature não serve: a imagem windows-2025 dá o recurso como desligado e traz as DLLs mesmo assim.
$hasMediaFoundation = Test-Path "$env:SystemRoot\System32\mfplat.dll"
Write-Report @(
    '',
    "windows: $([Environment]::OSVersion.Version)",
    "rustc: $(rustc --version)",
    "media-foundation-antes: $(if ($hasMediaFoundation) { 'instalado' } else { 'ausente' })"
)

# 1. Com a máquina como veio.
Assert-Success 'Simulada com o codificador de teste' $cli @('record', '--source', 'sim', '--encoder', 'test', '--seconds', '10', '--fps', '60', '--out', 'proof/sim-test.mp4')
Assert-Success 'Conferência do codificador de teste' $cli @('check', 'proof/sim-test.mp4', '--frames', '600')
Assert-Success 'Probe antes da instalação' $cli @('probe')
if (-not $hasMediaFoundation) {
    if (-not (Select-String -Path $report -Pattern '^Media Foundation: .*mfplat\.dll' -Quiet)) { throw 'o probe não disse que falta o Media Foundation' }
    Write-Report @('', 'probe-sem-media-foundation: abriu e avisou')
    $result = Install-WindowsFeature Server-Media-Foundation
    Write-Report @('', "media-foundation-instalado: $($result.Success)", "media-foundation-reinicio: $($result.RestartNeeded)")
    Assert-Success 'Probe depois da instalação' $cli @('probe')
}

# 2. Com o Media Foundation.
Assert-Success 'Simulada com o Media Foundation' $cli @('record', '--source', 'sim', '--encoder', 'mf', '--bitrate', '8', '--audio', 'sim', '--seconds', '10', '--fps', '60', '--out', 'proof/sim-mf.mp4')
if ($script:lines -match '^aviso: AAC') { throw 'o AAC do Windows não abriu, e o som saiu em PCM' }
Write-Report @('', 'media-foundation: funcionou', 'aac: funcionou')
Assert-Success 'Conferência do Media Foundation' $cli @('check', 'proof/sim-mf.mp4', '--frames', '600')

# Sem placa NVIDIA, a escolha automática cai para o Media Foundation e avisa.
$nvenc = Invoke-Logged 'Simulada com o NVENC' $cli @('record', '--source', 'sim', '--encoder', 'nvenc', '--seconds', '1', '--out', 'proof/sim-nvenc.mp4')
Write-Verdict 'nvenc' $nvenc
Assert-Success 'Simulada com a escolha automática' $cli @('record', '--source', 'sim', '--encoder', 'auto', '--seconds', '1', '--out', 'proof/sim-auto.mp4')
if ($nvenc -ne 0 -and -not ($script:lines -match '^aviso: NVENC')) { throw 'a queda do NVENC para o Media Foundation não foi avisada' }

# 3. Tentado e anotado, sem reprovar: depende de a máquina do CI ter tela.
$null = Invoke-Logged 'Tela com o codificador de teste' $cli @('record', '--source', 'screen', '--encoder', 'test', '--seconds', '3', '--fps', '30', '--out', 'proof/screen-test.mp4')
foreach ($method in 'wgc', 'dda') {
    $null = Invoke-Logged "Tela só com $method" $cli @('record', '--source', 'screen', '--method', $method, '--encoder', 'test', '--seconds', '3', '--fps', '30', '--out', "proof/screen-$method.mp4")
}
$null = Invoke-Logged 'diagnose' $cli @('diagnose', '--out', 'proof/diagnose')
$null = Invoke-Logged 'Tela com o Media Foundation' $cli @('record', '--source', 'screen', '--encoder', 'mf', '--seconds', '3', '--fps', '30', '--out', 'proof/screen-mf.mp4')

$code = Invoke-Logged 'HEVC pelo Media Foundation' $cli @('record', '--source', 'sim', '--encoder', 'mf', '--codec', 'hevc', '--seconds', '1', '--out', 'proof/sim-hevc.mp4')
Write-Verdict 'hevc' $code
$code = Invoke-Logged 'Som do computador' $cli @('record', '--source', 'sim', '--realtime', '--audio', 'system+mic', '--tracks', '2', '--seconds', '3', '--out', 'proof/computer-sound.mp4')
Write-Verdict 'som' $code '^erro: |dispositivo de som'
$code = Invoke-Logged 'sync-test' $cli @('sync-test', '--seconds', '5')
Write-Verdict 'sincronia' $code

# O aplicativo não tem console: é preciso esperar por ele, com limite. Precisa de tela e de placa, e por isso só anota.
foreach ($renderer in 'glow', 'wgpu') {
    $data = "proof/smoke-$renderer"
    $window = Start-Process $app @('--demo', '--smoke', '--renderer', $renderer, '--data', $data) -PassThru
    $null = $window.Handle # sem isto o PowerShell perde o código de saída
    if ($window.WaitForExit(60000)) {
        $result = "saída $($window.ExitCode)"
    } else {
        Stop-Process -Id $window.Id
        $result = 'não fechou em 60 s'
    }
    $log = Get-Content "$data/local/rewindeck.log" -Encoding utf8 -Tail 15 -ErrorAction SilentlyContinue
    Write-Report (@('', "janela-${renderer}: $result", '') + $log)
}
exit 0
