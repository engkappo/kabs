# Creates the private key that signs the Android app, and stores it in the
# GitHub repository's secrets so that every release is signed with it.
#
# Run it once, yourself:   & .\tools\make-signing-key.ps1
# You choose the password. It is not printed or saved anywhere by this script.
param(
    [string]$Repo = 'engkappo/kabs',
    [string]$Folder = (Join-Path $HOME 'kabs-signing')
)
$ErrorActionPreference = 'Stop'

function Find-OpenSsl {
    $found = Get-Command openssl -ErrorAction SilentlyContinue
    if ($found) { return $found.Source }
    $git = Join-Path $env:ProgramFiles 'Git\usr\bin\openssl.exe'
    if (Test-Path $git) { return $git }
    throw 'openssl was not found. It comes with Git for Windows.'
}

function Read-Plain([string]$Prompt) {
    $secure = Read-Host $Prompt -AsSecureString
    return [Net.NetworkCredential]::new('', $secure).Password
}

function Send-Secret([string]$Name, [string]$Value) {
    # Through standard input, so the value never appears on a command line.
    $Value | gh secret set $Name --repo $Repo
    if ($LASTEXITCODE -ne 0) { throw "could not store the secret $Name" }
}

$openssl = Find-OpenSsl
if (-not (Get-Command gh -ErrorAction SilentlyContinue)) { throw 'The GitHub CLI (gh) was not found.' }
$keystore = Join-Path $Folder 'kabs.p12'

if (Test-Path $keystore) {
    Write-Host "A key already exists at $keystore. It will be uploaded again, not replaced."
    $password = Read-Plain 'Its password'
} else {
    Write-Host 'Choose a password for the signing key: 8 or more English letters, digits or symbols.'
    Write-Host 'Write it down. Without it and the key file, updates cannot be signed.'
    $password = Read-Plain 'New password'
    if ($password -notmatch '^[\x20-\x7E]{8,}$') { throw 'Use at least 8 English letters, digits or symbols.' }
    if ($password -cne (Read-Plain 'Repeat password')) { throw 'The passwords do not match.' }
}

$work = Join-Path $Folder 'work'
try {
    New-Item -ItemType Directory -Force $Folder | Out-Null
    $env:KABS_PW = $password

    if (-not (Test-Path $keystore)) {
        New-Item -ItemType Directory -Force $work | Out-Null
        $key = Join-Path $work 'key.pem'
        $cert = Join-Path $work 'cert.pem'
        # openssl reports progress on standard error, which is not a failure.
        $ErrorActionPreference = 'Continue'
        & $openssl req -x509 -newkey rsa:4096 -sha256 -days 10000 -subj '/CN=Kabs' `
            -keyout $key -out $cert -passout env:KABS_PW 2>$null
        if ($LASTEXITCODE -ne 0) { throw 'openssl could not create the key' }
        & $openssl pkcs12 -export -inkey $key -in $cert -name kabs -out $keystore `
            -passin env:KABS_PW -passout env:KABS_PW
        if ($LASTEXITCODE -ne 0) { throw 'openssl could not write the key file' }
        $ErrorActionPreference = 'Stop'
    } else {
        $ErrorActionPreference = 'Continue'
        & $openssl pkcs12 -in $keystore -noout -passin env:KABS_PW 2>$null
        if ($LASTEXITCODE -ne 0) { throw 'That password does not open the key file.' }
        $ErrorActionPreference = 'Stop'
    }

    $OutputEncoding = New-Object Text.UTF8Encoding $false
    Send-Secret 'KABS_KEYSTORE_BASE64' ([Convert]::ToBase64String([IO.File]::ReadAllBytes($keystore)))
    Send-Secret 'KABS_KEYSTORE_PASSWORD' $password
    Send-Secret 'KABS_KEY_ALIAS' 'kabs'
} finally {
    Remove-Item Env:KABS_PW -ErrorAction SilentlyContinue
    if (Test-Path $work) { Remove-Item -Recurse -Force $work }
    $password = $null
}

Write-Host ''
Write-Host "Done. The key is in $keystore"
Write-Host 'Copy that file and the password somewhere safe, such as a USB stick.'
