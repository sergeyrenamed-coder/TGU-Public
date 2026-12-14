using System;
using System.Collections.Generic;
using System.Diagnostics;
using Windows.ApplicationModel.Background;
using Windows.ApplicationModel.Core;
using Windows.Networking.Vpn;

namespace RNMDVpnProviderBg
{
    public sealed class VpnBackgroundTask : IBackgroundTask
    {
        private const string PluginKey = "RNMDVpnProvider.Instance";

        public void Run(IBackgroundTaskInstance taskInstance)
        {
            var deferral = taskInstance.GetDeferral();
            try
            {
                var properties = (IDictionary<string, object>)CoreApplication.Properties;
                RnmdVpnPlugin plugin;
                if (properties.ContainsKey(PluginKey))
                {
                    plugin = properties[PluginKey] as RnmdVpnPlugin;
                }
                else
                {
                    plugin = new RnmdVpnPlugin();
                    properties.Add(PluginKey, plugin);
                }

                VpnChannel.ProcessEventAsync(plugin, taskInstance.TriggerDetails);
            }
            catch (Exception ex)
            {
                Debug.WriteLine("RNMD VPN background task failed: " + ex);
            }
            finally
            {
                deferral.Complete();
            }
        }
    }
}
