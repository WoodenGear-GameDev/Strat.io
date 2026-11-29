[CmdletBinding()]
param(
    [switch]$Release,
    [switch]$NoBuild,
    [switch]$ServerOnly,
    [switch]$NoBrowser,
    [switch]$ForceRestart
)

$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$ClientDir = Join-Path $RepoRoot "client"
$ProfileDir = if ($Release) { "release" } else { "debug" }
$MetaExe = Join-Path $RepoRoot "target\$ProfileDir\meta-server.exe"
$GameExe = Join-Path $RepoRoot "target\$ProfileDir\game-node.exe"

$MetaPort = 8080
$GamePort = 8081
$ClientPort = 5173

function Write-Info([string]$msg) {
    Write-Host "[launcher] $msg" -ForegroundColor Cyan
}

function Write-Ok([string]$msg) {
    Write-Host "[launcher] $msg" -ForegroundColor Green
}

function Write-Warn([string]$msg) {
    Write-Host "[launcher] $msg" -ForegroundColor Yellow
}

function Write-Err([string]$msg) {
    Write-Host "[launcher] $msg" -ForegroundColor Red
}

function Write-ServiceLine([string]$tag, [ConsoleColor]$color, [string]$line, [bool]$isErr) {
    $ts = (Get-Date).ToString("HH:mm:ss")
    if ($isErr) {
        Write-Host "[$ts][$tag] " -ForegroundColor $color -NoNewline
        Write-Host $line -ForegroundColor DarkYellow
    } else {
        Write-Host "[$ts][$tag] " -ForegroundColor $color -NoNewline
        Write-Host $line
    }
}

function Get-ListeningPid([int]$port) {
    try {
        $conn = Get-NetTCPConnection -LocalPort $port -State Listen -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($conn) { return [int]$conn.OwningProcess }
    } catch {}
    return $null
}

function Ensure-PortFree([int]$port, [string]$serviceName) {
    $pidHolding = Get-ListeningPid $port
    if (-not $pidHolding) { return }

    $procInfo = Get-Process -Id $pidHolding -ErrorAction SilentlyContinue
    $procName = if ($procInfo) { $procInfo.ProcessName } else { "PID $pidHolding" }

    if ($ForceRestart -and ($procName -in @("meta-server", "game-node", "node"))) {
        Write-Warn "Порт $port занят процессом $procName (PID $pidHolding) — останавливаю (-ForceRestart)..."
        & taskkill /T /F /PID $pidHolding 2>$null | Out-Null
        Start-Sleep -Milliseconds 400
        $still = Get-ListeningPid $port
        if ($still) {
            throw "Не удалось освободить порт $port (PID $still)."
        }
        return
    }

    throw "Порт $port ($serviceName) уже занят процессом '$procName' (PID $pidHolding). Остановите его или запустите с флагом -ForceRestart."
}

function Start-ManagedProcess {
    param(
        [string]$Tag,
        [ConsoleColor]$Color,
        [string]$FilePath,
        [string]$Arguments,
        [string]$WorkingDirectory,
        [hashtable]$EnvVars = @{}
    )

    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $FilePath
    $psi.Arguments = $Arguments
    $psi.WorkingDirectory = $WorkingDirectory
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.CreateNoWindow = $false
    $psi.StandardOutputEncoding = [System.Text.Encoding]::UTF8
    $psi.StandardErrorEncoding = [System.Text.Encoding]::UTF8

    foreach ($k in $EnvVars.Keys) {
        $psi.EnvironmentVariables[$k] = [string]$EnvVars[$k]
    }

    $proc = New-Object System.Diagnostics.Process
    $proc.StartInfo = $psi
    [void]$proc.Start()

    return [pscustomobject]@{
        Tag     = $Tag
        Color   = $Color
        Proc    = $proc
        OutTask = $proc.StandardOutput.ReadLineAsync()
        ErrTask = $proc.StandardError.ReadLineAsync()
    }
}

function Drain-ServiceOutput($entry) {
    while ($null -ne $entry.OutTask -and $entry.OutTask.IsCompleted) {
        try {
            $line = $entry.OutTask.GetAwaiter().GetResult()
        } catch {
            $entry.OutTask = $null
            break
        }
        if ($null -eq $line) {
            $entry.OutTask = $null
        } else {
            Write-ServiceLine $entry.Tag $entry.Color $line $false
            $entry.OutTask = $entry.Proc.StandardOutput.ReadLineAsync()
        }
    }
    while ($null -ne $entry.ErrTask -and $entry.ErrTask.IsCompleted) {
        try {
            $line = $entry.ErrTask.GetAwaiter().GetResult()
        } catch {
            $entry.ErrTask = $null
            break
        }
        if ($null -eq $line) {
            $entry.ErrTask = $null
        } else {
            Write-ServiceLine $entry.Tag $entry.Color $line $true
            $entry.ErrTask = $entry.Proc.StandardError.ReadLineAsync()
        }
    }
}

function Wait-HttpReady {
    param(
        [string]$Url,
        [string]$Name,
        [array]$Services,
        [int]$TimeoutSec = 30
    )

    $deadline = (Get-Date).AddSeconds($TimeoutSec)
    while ((Get-Date) -lt $deadline) {
        foreach ($svc in $Services) {
            Drain-ServiceOutput $svc
            if ($svc.Proc.HasExited) {
                Drain-ServiceOutput $svc
                throw "Процесс '$($svc.Tag)' завершился преждевременно с кодом $($svc.Proc.ExitCode)."
            }
        }
        try {
            $resp = Invoke-WebRequest -Uri $Url -UseBasicParsing -TimeoutSec 2 -ErrorAction Stop
            if ($resp.StatusCode -ge 200 -and $resp.StatusCode -lt 500) {
                Write-Ok "$Name готов ($Url)"
                return
            }
        } catch {}
        Start-Sleep -Milliseconds 200
    }
    throw "Таймаут ожидания запуска $Name ($Url)."
}

function Get-LanIp {
    try {
        $ip = Get-NetIPAddress -AddressFamily IPv4 -ErrorAction SilentlyContinue |
            Where-Object {
                $_.IPAddress -notlike "127.*" -and
                $_.IPAddress -notlike "169.254.*" -and
                $_.InterfaceAlias -notmatch "vEthernet|Loopback|WSL"
            } |
            Sort-Object -Property InterfaceMetric |
            Select-Object -First 1 -ExpandProperty IPAddress
        return $ip
    } catch {
        return $null
    }
}

function Stop-AllServices([array]$Services) {
    foreach ($svc in $Services) {
        if ($null -ne $svc -and $null -ne $svc.Proc -and -not $svc.Proc.HasExited) {
            try {
                & taskkill /T /F /PID $svc.Proc.Id 2>$null | Out-Null
            } catch {
                try { $svc.Proc.Kill() } catch {}
            }
        }
    }
}

$Services = @()

try {
    Set-Location $RepoRoot

    Write-Host ""
    Write-Host "==============================================" -ForegroundColor DarkCyan
    Write-Host "         Stratio — Локальный сервер           " -ForegroundColor White
    Write-Host "==============================================" -ForegroundColor DarkCyan
    Write-Info "Корень проекта: $RepoRoot"
    Write-Info "Профиль сборки: $ProfileDir$(if ($ServerOnly) { ' (только серверы)' } else { ' (серверы + веб-клиент)' })"

    # 1. Проверка инструментов
    if (-not $NoBuild -or -not (Test-Path $MetaExe) -or -not (Test-Path $GameExe)) {
        if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
            throw "Не найден 'cargo'. Установите Rust: https://rustup.rs/"
        }
    }
    if (-not $ServerOnly) {
        if (-not (Get-Command node -ErrorAction SilentlyContinue) -or -not (Get-Command npm -ErrorAction SilentlyContinue)) {
            throw "Не найден Node.js / npm. Установите Node.js 18+: https://nodejs.org/"
        }
    }

    # 2. Проверка занятости портов
    Ensure-PortFree $MetaPort "meta-server"
    Ensure-PortFree $GamePort "game-node"
    if (-not $ServerOnly) {
        Ensure-PortFree $ClientPort "client (Vite)"
    }

    # 3. Сборка Rust-серверов
    $needBuild = (-not $NoBuild) -or (-not (Test-Path $MetaExe)) -or (-not (Test-Path $GameExe))
    if ($needBuild) {
        Write-Info "Сборка meta-server и game-node ($ProfileDir)..."
        $buildArgs = @("build", "-p", "meta-server", "-p", "game-node")
        if ($Release) { $buildArgs += "--release" }
        & cargo @buildArgs
        if ($LASTEXITCODE -ne 0) {
            throw "Ошибка сборки cargo (код $LASTEXITCODE)."
        }
        Write-Ok "Серверные бинарники собраны."
    } else {
        Write-Info "Пропуск сборки (-NoBuild): используются готовые бинарники ($ProfileDir)."
    }

    # 4. Установка npm-зависимостей клиента при необходимости
    if (-not $ServerOnly) {
        $viteBin = Join-Path $ClientDir "node_modules\vite\bin\vite.js"
        if (-not (Test-Path $viteBin)) {
            Write-Info "Установка зависимостей веб-клиента (npm install)..."
            Push-Location $ClientDir
            try {
                & npm install
                if ($LASTEXITCODE -ne 0) {
                    throw "Ошибка npm install (код $LASTEXITCODE)."
                }
            } finally {
                Pop-Location
            }
            Write-Ok "Зависимости клиента установлены."
        }
    }

    # 5. Запуск сервисов
    Write-Info "Запуск meta-server (порт $MetaPort)..."
    $metaSvc = Start-ManagedProcess `
        -Tag "meta" `
        -Color Magenta `
        -FilePath $MetaExe `
        -Arguments "" `
        -WorkingDirectory $RepoRoot `
        -EnvVars @{
            "META_SERVER_ADDR" = "127.0.0.1:$MetaPort"
            "GAME_WS_URL"      = "ws://127.0.0.1:$GamePort/ws"
            "BALANCE_PATH"     = "config/balance.json"
        }
    $Services += $metaSvc
    Wait-HttpReady -Url "http://127.0.0.1:$MetaPort/health" -Name "meta-server" -Services $Services -TimeoutSec 25

    Write-Info "Запуск game-node (порт $GamePort)..."
    $gameSvc = Start-ManagedProcess `
        -Tag "game" `
        -Color Green `
        -FilePath $GameExe `
        -Arguments "" `
        -WorkingDirectory $RepoRoot `
        -EnvVars @{
            "GAME_NODE_ADDR"  = "127.0.0.1:$GamePort"
            "META_SERVER_URL" = "http://127.0.0.1:$MetaPort"
            "BALANCE_PATH"    = "config/balance.json"
        }
    $Services += $gameSvc
    Wait-HttpReady -Url "http://127.0.0.1:$GamePort/health" -Name "game-node" -Services $Services -TimeoutSec 25

    if (-not $ServerOnly) {
        Write-Info "Запуск веб-клиента Vite (порт $ClientPort)..."
        $viteJs = Join-Path $ClientDir "node_modules\vite\bin\vite.js"
        $nodeExe = (Get-Command node).Source
        $clientSvc = Start-ManagedProcess `
            -Tag "vite" `
            -Color Cyan `
            -FilePath $nodeExe `
            -Arguments "`"$viteJs`"" `
            -WorkingDirectory $ClientDir
        $Services += $clientSvc
        Wait-HttpReady -Url "http://127.0.0.1:$ClientPort" -Name "Веб-клиент" -Services $Services -TimeoutSec 30
    }

    # 6. Итоговый баннер
    $lanIp = Get-LanIp
    Write-Host ""
    Write-Host "==============================================" -ForegroundColor Green
    Write-Host "  Stratio запущен и готов к игре!" -ForegroundColor Green
    if (-not $ServerOnly) {
        Write-Host "  Игра (локально): http://localhost:$ClientPort" -ForegroundColor White
        if ($lanIp) {
            Write-Host "  Игра (в LAN):    http://${lanIp}:$ClientPort" -ForegroundColor Gray
        }
    }
    Write-Host "  Meta API:        http://127.0.0.1:$MetaPort" -ForegroundColor Gray
    Write-Host "  Game WebSocket:  ws://127.0.0.1:$GamePort/ws" -ForegroundColor Gray
    Write-Host "  Телеметрия:      logs\live.jsonl" -ForegroundColor Gray
    Write-Host "  Остановка:       нажмите Ctrl+C" -ForegroundColor Yellow
    Write-Host "==============================================" -ForegroundColor Green
    Write-Host ""

    if (-not $ServerOnly -and -not $NoBrowser) {
        Start-Process "http://localhost:$ClientPort" | Out-Null
    }

    # 7. Основной цикл мониторинга и вывода логов
    while ($true) {
        foreach ($svc in $Services) {
            Drain-ServiceOutput $svc
            if ($svc.Proc.HasExited) {
                Drain-ServiceOutput $svc
                throw "Сервис '$($svc.Tag)' неожиданно остановился (код выхода $($svc.Proc.ExitCode))."
            }
        }
        Start-Sleep -Milliseconds 80
    }
} catch {
    Write-Host ""
    Write-Err $_.Exception.Message
    exit 1
} finally {
    if ($Services.Count -gt 0) {
        Write-Host ""
        Write-Info "Остановка всех сервисов..."
        Stop-AllServices $Services
        Write-Ok "Все процессы остановлены."
    }
}
