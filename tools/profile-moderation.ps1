#Requires -Version 7.4
param(
    [Parameter(Mandatory)][uri]$Url,
    [Parameter(Mandatory)][string]$PublishableKey,
    [ValidateSet('Enroll','Queue','Hidden','Picture','Decide','Maintain')][string]$Command = 'Queue',
    [long]$After = 0,
    [long]$Report,
    [ValidateSet('approve_picture','remove_picture','allow_handle','require_rename','hide','restore','dismiss')]
    [string]$Decision,
    [string]$PicturePath
)
$ErrorActionPreference = 'Stop'
$local = $Url.Scheme -eq 'http' -and $Url.Host -eq '127.0.0.1'
if (-not $local -and ($Url.Scheme -ne 'https' -or $Url.Host -notlike '*.supabase.co' -or
        -not $PublishableKey.StartsWith('sb_publishable_'))) {throw 'Use the String project URL and a publishable key.'}
if ($Url.UserInfo -or $Url.Query -or $Url.Fragment -or $Url.AbsolutePath -ne '/') {throw 'Use the project origin.'}
$origin = $Url.AbsoluteUri.TrimEnd('/')
$headers = @{apikey=$PublishableKey}
function Call([string]$Route, $Body) {
    $request = @{
        Method='Post'; MaximumRedirection=0; Uri="$origin$Route"; Headers=$headers
        ContentType='application/json'; Body=($Body | ConvertTo-Json -Depth 8 -Compress)
    }
    Invoke-RestMethod @request
}
$email = Read-Host 'Moderator email'
$secret = Read-Host 'Moderator password' -AsSecureString
try {
    $value = [Net.NetworkCredential]::new('',$secret).Password
    $session = Call '/auth/v1/token?grant_type=password' @{email=$email;password=$value}
} finally {
    $value = $null
    $secret.Dispose()
}
$headers.Authorization = "Bearer $($session.access_token)"
try {
    $factor = @($session.user.factors | Where-Object { $_.factor_type -eq 'totp' -and $_.status -eq 'verified' }) | Select-Object -First 1
    if ($Command -eq 'Enroll') {
        if ($factor) {throw 'This account already has a verified authenticator.'}
        $factor = Call '/auth/v1/factors' @{factor_type='totp';friendly_name='String moderation'}
        Write-Host 'Add this setup code to your authenticator in a private terminal without transcription.'
        Write-Host $factor.totp.secret
    }
    if (-not $factor) {throw 'Use Enroll to set up the moderator authenticator first.'}
    $challenge = Call "/auth/v1/factors/$($factor.id)/challenge" @{}
    $code = Read-Host 'Authenticator code'
    $verified = Call "/auth/v1/factors/$($factor.id)/verify" @{challenge_id=$challenge.id;code=$code}
    $headers.Authorization = "Bearer $($verified.access_token)"
    $code = $null
    $session = $null
    switch ($Command) {
        Queue { Call '/rest/v1/rpc/string_profile' @{op='mod_queue';args=@{after=$After}} }
        Hidden { Call '/rest/v1/rpc/string_profile' @{op='mod_hidden';args=@{after=$After}} }
        Maintain { Call '/functions/v1/profile-media?op=maintenance' @{} }
        Decide {
            if (-not $Report -or -not $Decision) {throw 'Supply a report ID and a decision.'}
            Call '/rest/v1/rpc/string_profile' @{op='moderate';args=@{id=$Report;decision=$Decision}}
        }
        Picture {
            if (-not $Report -or -not $PicturePath -or (Test-Path -LiteralPath $PicturePath)) {
                throw 'Supply a report ID and a new path for the JPEG.'
            }
            $rows = Call '/rest/v1/rpc/string_profile' @{op='mod_queue';args=@{after=$Report-1}}
            $entry = @($rows | Where-Object { $_.id -eq $Report -and $_.kind -eq 'avatar' }) | Select-Object -First 1
            if (-not $entry) {throw 'The pending picture report is unavailable.'}
            $owner = ([guid]$entry.target).ToString()
            $revision = ([guid]$entry.revision).ToString()
            $endpoint = "$origin/functions/v1/profile-media?op=image&owner=$owner&revision=$revision"
            Invoke-WebRequest -MaximumRedirection 0 -Uri $endpoint -Headers $headers -OutFile $PicturePath
        }
    }
} finally {
    try { Call '/auth/v1/logout?scope=local' @{} | Out-Null } catch {}
    $headers.Remove('Authorization')
}
