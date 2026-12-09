using System.Security.Cryptography;
using System.Text;
using System.Text.Json;

namespace OpenRevo.Core;

public sealed partial class ReleaseUpdater
{
    public const string UpdatePublisherPublicKey = """
        -----BEGIN PUBLIC KEY-----
        MIIBojANBgkqhkiG9w0BAQEFAAOCAY8AMIIBigKCAYEAzWDP8wgAO89rh1P/f90K
        6gz4A6kaqIljJ/Ux0LTKW4c/y2BRb/N4EVDRsqjKPjfADlJE0BtzQEJljj8uSdOw
        3ABZCZtJfQkjLLaCWK2qpi6sHUXHhqz3sX97/7ETqyDwJq8uUDW+99k8AUVtarkI
        AzK4mI3PaSVhgcvx9g3M+Nq6U6CDECrIuZvLV/pq2k2ofh/ugiyKEbNZyNBev7tO
        Uadz1ZR0r9EEdDrTPBmEzmAlVgE+E8kF2Ur9EMlNCYCrb9IRQSEhkwkTtKXa4Jir
        Ku8FImU1su2qSt8xsQLgFyEMR0WEkVdwBV7G73YCx3Ta7j7T/te2ryV+G9KCuBx/
        4ZPV83Rtsx+UOfF/TQQfKUIHczRRXe4jAYNRu3jXAa1bTC1fO87wavdhpnnikofP
        sJaD4sgSkEaaNeYqd+pENESTWPN1RhcHt92XaoJf02CFm9AySf56UmaT98ayJVns
        h5FczBthIEuvo6UuGlgDehs6axq8Fqa3dcW+EiI7AvuxAgMBAAE=
        -----END PUBLIC KEY-----
        """;

    public static NativeRelease? ParseSignedCatalog(string json, Version current)
    {
        if (json.Length > 1536 * 1024) throw new IOException("更新清单超过大小限制。");
        using var document = JsonDocument.Parse(json, new JsonDocumentOptions { MaxDepth = 8 });
        var root = document.RootElement;
        if (root.ValueKind != JsonValueKind.Object || root.EnumerateObject().Count() != 3 ||
            root.GetProperty("Schema").GetInt32() != 1) throw new IOException("更新签名格式无效。");
        string payloadText = root.GetProperty("Payload").GetString() ?? "";
        string signatureText = root.GetProperty("Signature").GetString() ?? "";
        if (payloadText.Length > 1400 * 1024 || signatureText.Length != 512)
            throw new IOException("更新签名长度无效。");
        byte[] payload = Convert.FromBase64String(payloadText), signature = Convert.FromBase64String(signatureText);
        using var publisher = RSA.Create();
        publisher.ImportFromPem(UpdatePublisherPublicKey);
        if (!publisher.VerifyData(payload, signature, HashAlgorithmName.SHA256, RSASignaturePadding.Pss))
            throw new IOException("更新清单签名无效，已拒绝使用。");
        // Signed metadata must still satisfy the original repository/tag/name/size/hash checks.
        return ParseReleases(Encoding.UTF8.GetString(payload), current);
    }

    private async Task<NativeRelease?> CheckDomesticCatalogAsync(Version current, CancellationToken token)
    {
        using var deadline = CancellationTokenSource.CreateLinkedTokenSource(token);
        deadline.CancelAfter(TimeSpan.FromSeconds(8));
        using var request = new HttpRequestMessage(HttpMethod.Get,
            $"https://gitee.com/api/v5/repos/{MirrorRepository}/contents/update-manifest.json?ref=master");
        request.Headers.UserAgent.ParseAdd("OpenRevo-Native/" + current);
        using var response = await SendUpdateRequestAsync(request, deadline.Token);
        await response.Content.LoadIntoBufferAsync(2 * 1024 * 1024, deadline.Token);
        using var content = JsonDocument.Parse(await response.Content.ReadAsStringAsync(deadline.Token));
        if (content.RootElement.GetProperty("encoding").GetString() != "base64")
            throw new IOException("国内更新清单编码无效。");
        string encoded = content.RootElement.GetProperty("content").GetString() ?? "";
        if (encoded.Length > 2 * 1024 * 1024) throw new IOException("国内更新清单超过大小限制。");
        var result = ParseSignedCatalog(Encoding.UTF8.GetString(Convert.FromBase64String(encoded)), current);
        DiagnosticLog.Record("update.catalog.domestic.verified", new System.Text.Json.Nodes.JsonObject { ["version"] = result?.Version.ToString() });
        return result;
    }
}
