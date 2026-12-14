using System;
using Windows.ApplicationModel.Activation;
using Windows.ApplicationModel.Core;
using Windows.Storage;
using Windows.UI.Xaml;
using Windows.UI.Xaml.Controls;

namespace RNMDVpnProvider
{
    sealed partial class App : Application
    {
        public App()
        {
            InitializeComponent();
        }

        protected override void OnLaunched(LaunchActivatedEventArgs e)
        {
            Frame frame = Window.Current.Content as Frame;
            if (frame == null)
            {
                frame = new Frame();
                Window.Current.Content = frame;
            }

            if (frame.Content == null)
            {
                frame.Navigate(typeof(MainPage));
            }

            Window.Current.Activate();
        }

        protected override async void OnActivated(IActivatedEventArgs args)
        {
            if (args.Kind == ActivationKind.Protocol && args is ProtocolActivatedEventArgs protocolArgs)
            {
                try
                {
                    string action = protocolArgs.Uri.Host.ToLowerInvariant();
                    if (action == "connect")
                    {
                        ApplicationData.Current.LocalSettings.Values["LastAction"] =
                            await VpnProfileManager.ConnectAsync();
                    }
                    else if (action == "disconnect")
                    {
                        ApplicationData.Current.LocalSettings.Values["LastAction"] =
                            await VpnProfileManager.DisconnectAsync();
                    }
                    else if (action == "install")
                    {
                        ApplicationData.Current.LocalSettings.Values["LastAction"] =
                            await VpnProfileManager.EnsureProfileAsync();
                    }
                    else
                    {
                        ApplicationData.Current.LocalSettings.Values["LastAction"] =
                            "Unknown RNMD VPN command: " + action;
                    }
                }
                catch (Exception ex)
                {
                    ApplicationData.Current.LocalSettings.Values["LastError"] = ex.ToString();
                }

                CoreApplication.Exit();
                return;
            }

            base.OnActivated(args);
        }
    }
}
