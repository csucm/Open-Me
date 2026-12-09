using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Markup;

namespace OpenRevo.Native;

// XAML returns an IInspectable whose runtime name may describe only its base
// class. Tell CsWinRT the concrete type known at this source call site; this
// uses the generated projection and keeps the original native reference alive.
internal static class XamlProjection
{
    internal static T Load<T>(string xaml) where T:class=>Project<T>(XamlReader.Load(xaml));
    internal static T Project<T>(object value) where T:class
    {
        if(value is T typed)return typed;
        if(value is WinRT.IWinRTObject projected)
        {
            var result=WinRT.MarshalInspectable<T>.FromAbi(projected.NativeObject.ThisPtr);
            GC.KeepAlive(value);return result;
        }
        throw new InvalidCastException("Expected "+typeof(T).FullName+", received "+value?.GetType().FullName);
    }
}
