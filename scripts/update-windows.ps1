# Roda no CI, como administrador: instala o Rewindeck, abre, deixa o ajudante trocá-lo por outro igual e confere que ele voltou.
# Mexe no computador de verdade. Uso: .\scripts\update-windows.ps1 target\Rewindeck-setup-0.9.2.exe
param([Parameter(Mandatory)] [string] $Setup)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes

$folder = "$env:ProgramFiles\Rewindeck"
$program = "$folder\rewindeck.exe"
$update = "$folder\update"
$log = "$env:APPDATA\Rewindeck\logs\rewindeck.log"
$back = "$env:LOCALAPPDATA\Rewindeck\volta.json"

function Wait-Until([string] $what, [int] $seconds, [scriptblock] $done) {
    $limit = (Get-Date).AddSeconds($seconds)
    while (-not (& $done)) {
        if ((Get-Date) -gt $limit) {
            Get-Content $log -Encoding utf8 -Tail 30 -ErrorAction SilentlyContinue | Out-Host
            throw "não aconteceu em $seconds s: $what"
        }
        Start-Sleep -Milliseconds 200
    }
    "ok: $what"
}
function Get-Opened { @(Get-Process rewindeck -ErrorAction SilentlyContinue | Where-Object Path -eq $program) }
# A janela do programa. A sobreposição tem outro título.
function Get-Window {
    $element = [Windows.Automation.AutomationElement]
    $named = New-Object Windows.Automation.PropertyCondition $element::NameProperty, 'Rewindeck'
    $element::RootElement.FindFirst('Children', $named)
}
function Get-Openings { @(if (Test-Path $log) { Select-String -Path $log -Pattern 'Rewindeck v\S+ aberto' }).Count }

$installed = Start-Process $Setup '/S' -Wait -PassThru
if ($installed.ExitCode -ne 0) { throw "o instalador saiu com $($installed.ExitCode)" }
$hash = (Get-FileHash $program).Hash
# Um byte a mais não impede o programa de abrir, e mostra depois se o arquivo foi trocado.
$file = [IO.File]::Open($program, 'Append')
$file.WriteByte(0)
$file.Close()

Start-Process $program '--from-task'
Wait-Until 'o programa abriu' 30 { (Get-Openings) -eq 1 }
if (Get-Window) { throw 'a janela abriu sem ninguém pedir' }
$old = (Get-Opened)[0]

# O que o clique no aviso faz.
New-Item -ItemType Directory -Force $update | Out-Null
Copy-Item $Setup $update
Copy-Item $program $update
$version = (Get-Item $Setup).VersionInfo.ProductVersion.Trim()
Set-Content $back (@{ version = $version; section = 'Logs'; video = $null; place = @(100, 80, 1300, 840) } | ConvertTo-Json)
$helper = Start-Process "$update\rewindeck.exe" 'update-install' -PassThru
$null = $helper.Handle # sem isto o PowerShell perde o código de saída

Start-Sleep 3
if ($helper.HasExited -or (Get-FileHash $program).Hash -eq $hash) { throw 'o ajudante não esperou o programa fechar' }
Stop-Process -Id $old.Id
if (-not $helper.WaitForExit(60000)) { throw 'o ajudante não terminou' }
if ($helper.ExitCode -ne 0) { throw "o ajudante saiu com $($helper.ExitCode)" }
Wait-Until 'o arquivo foi trocado' 5 { (Get-FileHash $program).Hash -eq $hash }
Wait-Until 'o programa abriu de novo' 30 { (Get-Openings) -eq 2 -and (Get-Opened).Count -eq 1 }
Wait-Until 'a janela voltou' 30 { $null -ne (Get-Window) }
if (Test-Path $back) { throw 'o estado da janela não foi usado' }
if (Select-String -Path $log -Pattern 'atualização não entrou' -Quiet) { throw 'o programa achou que a atualização falhou' }

# O instalador aberto pela pessoa, com o programa aberto: ele fecha o programa e o abre de novo.
$old = (Get-Opened)[0]
$again = Start-Process $Setup '/S' -PassThru
$null = $again.Handle
# O -Wait esperaria também o programa que o instalador abre.
if (-not $again.WaitForExit(60000)) { throw 'com o programa aberto, o instalador não terminou' }
if ($again.ExitCode -ne 0) { throw "com o programa aberto, o instalador saiu com $($again.ExitCode)" }
Wait-Until 'o programa aberto deu lugar a outro' 30 { (Get-Openings) -eq 3 -and (Get-Opened).Count -eq 1 -and (Get-Opened)[0].Id -ne $old.Id }
Wait-Until 'a janela voltou de novo' 30 { $null -ne (Get-Window) }
if (-not (Select-String -Path $log -Pattern 'fechado de fora' -Quiet)) { throw 'o programa não terminou por conta própria' }
Stop-Process -Id (Get-Opened)[0].Id
