// Fixed paths retired from 0.7.2. Digests are from RC-105 and the three retained RC-104/106 test installer layouts.
procedure FormerPayloadFiles(Restore: Boolean);
begin
  HandleFormerFile(Restore, 'OpenRevo.ResidentProtocol.dll',
    '|46634e0b832b1794ba0014b15ec4b979fc18dfa81f365170c7436fd926a5eb1b|67d40bd993b7ac7ec48a286f9c25ec5beba19959cb55099b936ea688e1564289|b806f1a52ecf59ca864b187ffeec40914bef9a442b6afb323a2719f093737110|');
  HandleFormerFile(Restore, 'RELEASE-0.7.2.md',
    '|e3cbff931cdafc07404e7f83f82e3991a600731649f8e6a9e4bf426d04698a48|');
  HandleFormerFile(Restore, 'licenses\Windows-SDK-projection.txt',
    '|4f9284f622ac0e9c4edc2e3d2e3a28c938b4204ddeea252fa04870212a92051b|');
  HandleFormerFile(Restore, 'licenses\interactive-experiences\license.txt',
    '|5b11e6347756e40fe0274bc08c97f89201b94f0d50181a09a00f1f4740840501|');
  HandleFormerFile(Restore, 'licenses\windows-app-sdk\NOTICE.txt',
    '|572b43d41dea717dae7dc5de69acb20a74df025e8f5a3c0aa6f7bca02615e23c|');
  HandleFormerFile(Restore, 'licenses\windows-app-sdk\license.txt',
    '|5b11e6347756e40fe0274bc08c97f89201b94f0d50181a09a00f1f4740840501|');
  HandleFormerFile(Restore, 'licenses\winui\NOTICE.txt',
    '|e25393c0d340a1821827b093fa4dbbfcccd8feb7bf769e7fa773e3955cd5314b|');
  HandleFormerFile(Restore, 'licenses\winui\license.txt',
    '|5b11e6347756e40fe0274bc08c97f89201b94f0d50181a09a00f1f4740840501|');
  HandleFormerFile(Restore, 'panel-native\Microsoft.InteractiveExperiences.Projection.dll',
    '|588f22ec752374bc7fbc8c4dd53a1eee36850eaaad94d175da09d3caeda1395a|');
  HandleFormerFile(Restore, 'panel-native\Microsoft.Security.Authentication.OAuth.Projection.dll',
    '|4bbfce3f3e7d15625681dae8f2caec2e4f3d5133d806037ccf0ccb97bab4c939|');
  HandleFormerFile(Restore, 'panel-native\Microsoft.WinUI.dll',
    '|c3b1c90d3a1c5966f19db50fb9e9849f8115e8d22abe9dd614584c2d74bc8c1c|');
  HandleFormerFile(Restore, 'panel-native\Microsoft.Windows.AppLifecycle.Projection.dll',
    '|2069e1089147641400908e3379479877eb77f40cf01e48b81bcfbcd7bcd5e64f|');
  HandleFormerFile(Restore, 'panel-native\Microsoft.Windows.AppNotifications.Builder.Projection.dll',
    '|c2ccc60c6ca0e193617e5a68d6b3bcaec829427b44c92523f69d714cd5d78a37|');
  HandleFormerFile(Restore, 'panel-native\Microsoft.Windows.AppNotifications.Projection.dll',
    '|185dac5d668e42b05b3be6f399c577abe05b0e3751965337d4550c4132e2157a|');
  HandleFormerFile(Restore, 'panel-native\Microsoft.Windows.ApplicationModel.Background.Projection.dll',
    '|93fc465da0b8eff22356c46d7fa17882adbe67b8f48e50ab6d7987cd358d01ff|');
  HandleFormerFile(Restore, 'panel-native\Microsoft.Windows.ApplicationModel.DynamicDependency.Projection.dll',
    '|8f9a81f9c426b5340d6a80692ffd496a7a3d8e715d3e86160ca00e31580b4a11|');
  HandleFormerFile(Restore, 'panel-native\Microsoft.Windows.ApplicationModel.Resources.Projection.dll',
    '|ab664c65b10d51dddbb6e237abd4eb1da2c05b075e787352f1ba6403a53594c8|');
  HandleFormerFile(Restore, 'panel-native\Microsoft.Windows.ApplicationModel.WindowsAppRuntime.Projection.dll',
    '|1eb499c9d2e95bb5836510ff4c5175b67787bfb2cadc98ba7c0419b4de3f03f1|');
  HandleFormerFile(Restore, 'panel-native\Microsoft.Windows.BadgeNotifications.Projection.dll',
    '|3f5ef67aec6441e465413371ffdb2063073f43b598cd5b8f8270f56793309114|');
  HandleFormerFile(Restore, 'panel-native\Microsoft.Windows.Foundation.Projection.dll',
    '|860b2369b8cbd3fcd179f96f278f65981b9bf5461b29c722cc78eae1b477cdc5|');
  HandleFormerFile(Restore, 'panel-native\Microsoft.Windows.Management.Deployment.Projection.dll',
    '|0da7f4fa936b65b14d8597724083202074eb4c5258aaead99144c593c415681e|');
  HandleFormerFile(Restore, 'panel-native\Microsoft.Windows.Media.Capture.Projection.dll',
    '|95a8d7bc06d03763aec537b10ca3449adbb0134aad4ee6e42df83ce4c2df3315|');
  HandleFormerFile(Restore, 'panel-native\Microsoft.Windows.PushNotifications.Projection.dll',
    '|d1551c8233e4eebb5944eb82731e87dcdc5e05a558a7910bd1f1f0f6a654ebce|');
  HandleFormerFile(Restore, 'panel-native\Microsoft.Windows.SDK.NET.dll',
    '|c633ab241cd09846c2aa409f0bee2026962610404a7bf132c75cbd66b0e5a9f4|');
  HandleFormerFile(Restore, 'panel-native\Microsoft.Windows.Security.AccessControl.Projection.dll',
    '|c333b08e77b089c8165ca02a079f0eeae323f2c338d503a3a9964fb0a61709a3|');
  HandleFormerFile(Restore, 'panel-native\Microsoft.Windows.Storage.Pickers.Projection.dll',
    '|ed6c1d4b64680ad9695f68a8fc66b0306bb5341bf3083689d3625e7fafa7aa42|');
  HandleFormerFile(Restore, 'panel-native\Microsoft.Windows.Storage.Projection.dll',
    '|b02beea6e73508e7ffa0fe4038bf81968c71125f4c13e4b93f72a779d2d7fea2|');
  HandleFormerFile(Restore, 'panel-native\Microsoft.Windows.System.Power.Projection.dll',
    '|25230734062eb1a6b8937f4892365cc4ab00b09e39527b45c3111d9269965f63|');
  HandleFormerFile(Restore, 'panel-native\Microsoft.Windows.System.Projection.dll',
    '|24db5c2c0e4c5a4abc5c2d1e9e0b69c57056ee60d56033b6ba767ab599104bdd|');
  HandleFormerFile(Restore, 'panel-native\Microsoft.WindowsAppRuntime.Bootstrap.Net.dll',
    '|8014a0d9a8c9e376d7e620f350933b42056cfc5f9cf1eb67feced096ec9b9c21|');
  HandleFormerFile(Restore, 'panel-native\Open Revo.deps.json',
    '|7445ae999839e341ae78b1f54bece5b1f17539ada8c07e0deb35764b2bfce505|1af33720af2ba0308eda0eaa0acf9481b7ccc9aa858f9fe579ffaf3d5a551db1|');
  HandleFormerFile(Restore, 'panel-native\Open Revo.dll',
    '|6fca1e61e68e38855472a3973eb87e9c25731e0af7efd7bdddc04bfe47111d98|f2341d11fe7072c5e31e998b52b8083b17a9a7d91c22a8b36554feb14ac8e22e|5f533a86a9cadb694b8790d4a338f7d4890ae3fb3345883cf53f164bd29cc93d|5da02248ab2fce1211fb1e64594200a92105ad8aab288d25815161a7c9895805|');
  HandleFormerFile(Restore, 'panel-native\Open Revo.runtimeconfig.json',
    '|67772d40311b852d20bf94e30281af786b056b85cb0a63d62579b908644bad60|');
  HandleFormerFile(Restore, 'panel-native\OpenRevo.Core.dll',
    '|475fb5f6a9a80edb1c198b36e7ea723f31dbe111260b4d80a3311d661c9b47e7|16dc848572e9b74821243eb8747dfe0ad1fd1c6a823e6b99d67e187ce2c434c4|');
  HandleFormerFile(Restore, 'panel-native\OpenRevo.PluginHost.dll',
    '|1039e60dfabf6d2fe1d5118ff847633aae2f2a3382145e5d353cb38e5dc421d6|8f06828abdf458a01ea014e71567c28316faa4156c0f45f417653ba22b7d0ae3|');
  HandleFormerFile(Restore, 'panel-native\OpenRevo.PluginSdk.dll',
    '|283a64a7c2d0ea89a53dc3afa3979ed0a5aaa8108b68fb25c463efc26ceb2a06|fafd45245c089dc3ebba352ea355f02085ecf963daa8c53ac9ca8e56f7f48f9a|');
  HandleFormerFile(Restore, 'panel-native\OpenRevo.ResidentProtocol.dll',
    '|46634e0b832b1794ba0014b15ec4b979fc18dfa81f365170c7436fd926a5eb1b|67d40bd993b7ac7ec48a286f9c25ec5beba19959cb55099b936ea688e1564289|b806f1a52ecf59ca864b187ffeec40914bef9a442b6afb323a2719f093737110|');
  HandleFormerFile(Restore, 'panel-native\WinRT.Runtime.dll',
    '|bcf3a14e8712a90837fc5c0d8c8a24696af2bd7f74e9767597ec81ededfb23db|');
end;
