using System;
using Windows.UI.Xaml;
using Windows.UI.Xaml.Controls;

namespace RNMDVpnProvider
{
    public sealed partial class MainPage : Page
    {
        public MainPage()
        {
            InitializeComponent();
        }

        private async void Install_Click(object sender, RoutedEventArgs e)
        {
            await RunAction(VpnProfileManager.EnsureProfileAsync());
        }

        private async void Connect_Click(object sender, RoutedEventArgs e)
        {
            await RunAction(VpnProfileManager.ConnectAsync());
        }

        private async void Disconnect_Click(object sender, RoutedEventArgs e)
        {
            await RunAction(VpnProfileManager.DisconnectAsync());
        }

        private async System.Threading.Tasks.Task RunAction(System.Threading.Tasks.Task<string> action)
        {
            try
            {
                StatusText.Text = await action;
            }
            catch (Exception ex)
            {
                StatusText.Text = ex.ToString();
            }
        }
    }
}
