# Requests $Url without curl.exe, which some Windows systems lack. HTTPS alone, for redirects too.
function Invoke-HttpsRequest {
    param([string] $Url, [string] $Method = 'GET', [string] $Destination, [int] $Redirects = 10)

    $result = @{ Status = '-'; Text = ''; Location = ''; Problem = '' }
    try {
        [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
        while ($true) {
            if (([Uri] $Url).Scheme -cne 'https') { throw 'The address is not HTTPS.' }
            $request = [Net.HttpWebRequest]::Create($Url)
            $request.Method = $Method
            $request.AllowAutoRedirect = $false
            $request.UserAgent = 'parley'
            $request.Timeout = 30000
            $request.ReadWriteTimeout = 30000
            try {
                $response = $request.GetResponse()
            } catch {
                $cause = $_.Exception
                while ($cause -and -not $cause.Response) { $cause = $cause.InnerException }
                if (-not $cause) { throw }
                $response = $cause.Response
            }
            try {
                $status = [int] $response.StatusCode
                $next = $response.Headers['Location']
                if ($status -ge 300 -and $status -lt 400 -and $next) {
                    $next = (New-Object Uri ([Uri] $Url), $next).AbsoluteUri
                    if ($Redirects-- -gt 0) { $Url = $next; continue }
                    $result.Location = $next
                }
                if ($Method -ceq 'GET' -and $status -ge 200 -and $status -lt 300) {
                    $body = $response.GetResponseStream()
                    if ($Destination) {
                        $file = [IO.File]::Create($Destination)
                        try { $body.CopyTo($file) } finally { $file.Close() }
                    } else {
                        $result.Text = (New-Object IO.StreamReader $body).ReadToEnd()
                    }
                }
                $result.Status = [string] $status
            } finally {
                $response.Close()
            }
            break
        }
    } catch {
        $result.Problem = $_.Exception.GetBaseException().Message
    }
    return $result
}
