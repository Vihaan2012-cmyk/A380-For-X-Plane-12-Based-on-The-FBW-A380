import React from 'react';
import { Addon, AddonTrack } from 'renderer/utils/InstallerConfiguration';
import { PromptModal } from 'renderer/components/Modal';
import { ButtonType } from 'renderer/components/Button';
import { deleteDownload, registerNewDownload, updateDownloadProgress } from 'renderer/redux/features/downloads';
import { Directories } from 'renderer/utils/Directories';
import { InstallStatus, InstallStatusCategories } from 'renderer/components/AddonSection/Enums';
import settings from 'renderer/rendererSettings';
import { store } from 'renderer/redux/store';
import { InstallState, setInstallStatus } from 'renderer/redux/features/installStatus';
import { setSelectedTrack } from 'renderer/redux/features/selectedTrack';
import { setInstalledTrack } from 'renderer/redux/features/installedTrack';
import path from 'path';
import { ipcRenderer, shell } from 'electron';
import channels from 'common/channels';
import { ErrorDialog } from 'renderer/components/Modal/ErrorDialog';
import { setAddonAndTrackLatestReleaseInfo } from 'renderer/redux/features/latestVersionNames';
import { xplaneSimArgs } from 'renderer/utils/SimManager';

interface XPlaneEngineEvent {
  kind: 'status' | 'log' | 'progress' | 'done';
  text?: string;
  value?: number;
  ok?: boolean;
}

interface XPlaneStatus {
  xplane?: string | null;
  installed: string | null;
  textures?: number | null;
  running?: string | null;
  page?: string | null;
  latest: string | null;
  notes: string;
  error: string | null;
}

export enum InstallResult {
  Success,
  Failure,
  Cancelled,
}

export class InstallManager {
  private static abortControllers = (() => {
    const arr = new Array<AbortController>(20);

    arr.fill(new AbortController());

    return arr;
  })();

  /// The sound pick, asked once (at the first install, or when the installer opens with none stored).
  public static async askSounds(showModal: (modal: React.JSX.Element) => Promise<boolean>): Promise<string> {
    const stored = settings.get('mainSettings.sounds') as string | null;
    if (stored === 'fbw' || stored === 'ftsim') {
      return stored;
    }
    const ftsim = await showModal(
      <PromptModal
        title="Aircraft sounds"
        bodyText={
          'Which sounds should the A380 use? You can switch at any time in the EFB (Settings, Audio) or in these settings.\n\n' +
          "**FlyByWire**: FlyByWire's own A380 recordings, downloaded from FlyByWire's GitHub.\n\n" +
          "**FTSiM+**: FTSiM+Sounds' A380RR pack, downloaded from MEGA. FlyByWire's sounds fill in what it lacks."
        }
        cancelText="FlyByWire"
        confirmText="FTSiM+"
        confirmColor={ButtonType.Emphasis}
      />,
    );
    const sounds = ftsim ? 'ftsim' : 'fbw';
    settings.set('mainSettings.sounds', sounds);
    settings.set('mainSettings.soundsApply', true);
    return sounds;
  }

  public static async installAddon(
    addon: Addon,
    showModal: (modal: React.JSX.Element) => Promise<boolean>,
  ): Promise<InstallResult> {
    const track = this.getAddonSelectedTrack(addon);
    if (addon.engine === 'amdb-bridge') {
      const status = await this.queryXPlaneEngine(addon);
      const open = await showModal(
        <PromptModal
          title="AMDB Bridge"
          bodyText={`AMDB Bridge ${status?.latest ?? ''} installs with its own setup. Open its download page on GitHub?`}
          confirmText="Open"
          confirmColor={ButtonType.Positive}
        />,
      );
      if (open) {
        await shell.openExternal(
          status?.page ?? `https://github.com/${addon.repoOwner}/${addon.repoName}/releases/latest`,
        );
      }
      this.setCurrentInstallState(addon, await this.determineAddonInstallStatus(addon));
      return InstallResult.Cancelled;
    }

    const sounds = await this.askSounds(showModal);
    const applySounds = settings.get('mainSettings.soundsApply') === true;

    const abortControllerID = this.lowestAvailableAbortControllerID();
    this.abortControllers[abortControllerID] = new AbortController();
    const signal = this.abortControllers[abortControllerID].signal;

    store.dispatch(registerNewDownload({ id: addon.key, module: '', moduleCount: 1, abortControllerID }));
    this.setCurrentInstallState(addon, { status: InstallStatus.DownloadPrep });

    const ourInstallID = Math.floor(Math.random() * 1_000_000);
    let lastStatus = '';
    let lastPercent = 0;

    const handleEngineEvent = (_: unknown, installID: number, event: XPlaneEngineEvent) => {
      if (installID !== ourInstallID) {
        return;
      }

      switch (event.kind) {
        case 'status':
          lastStatus = (event.text ?? '').replace(/\.\.\.$/, '');
          console.log('[InstallManager](installAddon)', event.text);
          break;
        case 'progress':
          lastPercent = Math.round((event.value ?? 0) * 100);
          break;
        case 'log':
          console.log('[InstallManager](installAddon)', event.text);
          return;
        default:
          return;
      }

      if (lastStatus.startsWith('Downloading')) {
        this.setCurrentInstallState(addon, { status: InstallStatus.Downloading });
        store.dispatch(
          updateDownloadProgress({
            id: addon.key,
            module: lastStatus.replace(/^Downloading\s*/, ''),
            progress: {
              interrupted: false,
              totalPercent: lastPercent,
              splitPartPercent: 0,
              splitPartIndex: 0,
              splitPartCount: 0,
            },
          }),
        );
      } else if (lastStatus) {
        this.setCurrentInstallState(addon, {
          status: InstallStatus.Decompressing,
          percent: lastPercent,
          entry: lastStatus,
        });
      }
    };

    ipcRenderer.on(channels.xplaneEngine.event, handleEngineEvent);
    signal.addEventListener('abort', () => ipcRenderer.send(channels.xplaneEngine.cancel, ourInstallID));

    const textures = track.releaseModel.type === 'xplaneEngine' ? track.releaseModel.textures : undefined;
    const result: XPlaneEngineEvent = await ipcRenderer.invoke(channels.xplaneEngine.install, ourInstallID, [
      'install',
      ...xplaneSimArgs(addon.simulator),
      '--xplane',
      Directories.simulatorBasePath(addon.simulator),
      ...(textures ? ['--textures', String(textures)] : []),
      '--sounds',
      sounds,
      ...(applySounds ? ['--sounds-apply'] : []),
    ]);

    ipcRenderer.removeListener(channels.xplaneEngine.event, handleEngineEvent);

    const refreshLater = (timeout = 3_000) =>
      setTimeout(async () => {
        store.dispatch(deleteDownload({ id: addon.key }));
        this.setCurrentInstallState(addon, await this.determineAddonInstallStatus(addon));
      }, timeout);

    if (signal.aborted) {
      this.setCurrentInstallState(addon, { status: InstallStatus.DownloadCanceled, timestamp: Date.now() });
      refreshLater();
      return InstallResult.Cancelled;
    }

    if (!result.ok) {
      console.error('[InstallManager](installAddon)', result.text);
      this.setCurrentInstallState(addon, { status: InstallStatus.DownloadError });
      await showModal(<ErrorDialog error={new Error(result.text)} />);
      refreshLater();
      return InstallResult.Failure;
    }

    if (applySounds) {
      settings.set('mainSettings.soundsApply', false);
    }
    this.notifyDownload(addon, true);
    this.setCurrentlyInstalledTrack(addon, track);
    this.setCurrentInstallState(addon, { status: InstallStatus.DownloadDone });
    refreshLater();

    return InstallResult.Success;
  }

  private static async queryXPlaneEngine(addon: Addon): Promise<XPlaneStatus | null> {
    const args =
      addon.engine === 'amdb-bridge'
        ? ['amdb-status']
        : ['status', ...xplaneSimArgs(addon.simulator), '--xplane', Directories.simulatorBasePath(addon.simulator)];
    try {
      return (await ipcRenderer.invoke(channels.xplaneEngine.query, args)) as XPlaneStatus;
    } catch (e) {
      console.error('[InstallManager](queryXPlaneEngine)', e);
      return null;
    }
  }

  private static async determineAddonInstallStatus(addon: Addon): Promise<InstallState> {
    const status = await this.queryXPlaneEngine(addon);

    if (!status) {
      return { status: InstallStatus.Unknown };
    }

    if (status.error) {
      console.warn('[InstallManager](determineAddonInstallStatus)', status.error);
    }

    const installed = status.running || status.installed;

    for (const track of addon.tracks) {
      store.dispatch(
        setAddonAndTrackLatestReleaseInfo({
          addonKey: addon.key,
          trackKey: track.key,
          info: { name: status.latest ?? installed ?? 'unknown', changelogUrl: undefined, releaseDate: Date.now() },
        }),
      );
    }

    if (!installed) {
      return { status: InstallStatus.NotInstalled };
    }

    const installedTrack =
      addon.tracks.find(
        (track) =>
          track.releaseModel.type === 'xplaneEngine' &&
          (track.releaseModel.textures ?? null) === (addon.engine === 'amdb-bridge' ? null : (status.textures ?? 4096)),
      ) ?? this.defaultTrack(addon);

    if (!store.getState().selectedTracks[addon.key]) {
      this.setCurrentSelectedTrack(addon, installedTrack);
    }
    this.setCurrentlyInstalledTrack(addon, installedTrack);

    if (this.getAddonSelectedTrack(addon).key !== installedTrack.key) {
      return { status: InstallStatus.TrackSwitch };
    }

    if (status.latest && status.latest !== installed) {
      return { status: InstallStatus.NeedsUpdate };
    }

    if (addon.engine !== 'amdb-bridge' && settings.get('mainSettings.soundsApply') === true) {
      return { status: InstallStatus.NeedsUpdate };
    }

    return { status: InstallStatus.UpToDate };
  }

  public static cancelDownload(addon: Addon): void {
    const download = store.getState().downloads.find((it) => it.id === addon.key);
    if (!download) {
      throw new Error('[InstallManager](cancelDownload) Cannot cancel when no addon download is ongoing');
    }

    this.abortControllers[download.abortControllerID]?.abort();
  }

  public static async uninstallAddon(addon: Addon, showModal: (modal: JSX.Element) => Promise<boolean>): Promise<void> {
    const doUninstall = await showModal(
      <PromptModal
        title="Are you sure?"
        bodyText={`You are about to uninstall the addon **${addon.name}**. You cannot undo this, except by reinstalling.`}
        confirmColor={ButtonType.Danger}
      />,
    );

    if (!doUninstall) {
      return;
    }

    if (addon.engine === 'amdb-bridge') {
      await showModal(
        <PromptModal
          title="AMDB Bridge"
          bodyText="AMDB Bridge has its own uninstaller: remove it in Windows Settings, Apps, Installed apps."
          confirmText="Open Settings"
          confirmColor={ButtonType.Neutral}
        />,
      ).then((open) => open && shell.openExternal('ms-settings:appsfeatures'));
      this.setCurrentInstallState(addon, await this.determineAddonInstallStatus(addon));
      return;
    }

    const result: XPlaneEngineEvent = await ipcRenderer.invoke(
      channels.xplaneEngine.install,
      Math.floor(Math.random() * 1_000_000),
      ['uninstall', ...xplaneSimArgs(addon.simulator), '--xplane', Directories.simulatorBasePath(addon.simulator)],
    );
    if (!result.ok) {
      await showModal(<ErrorDialog error={new Error(result.text)} />);
    }
    this.setCurrentInstallState(addon, await this.determineAddonInstallStatus(addon));
    this.setCurrentlyInstalledTrack(addon, null);
  }

  public static async getAddonInstallState(addon: Addon): Promise<InstallState> {
    const status = store.getState().installStatus[addon.key] as InstallState;

    if (status) {
      return status;
    }

    return this.refreshAddonInstallState(addon);
  }

  public static async refreshAddonInstallState(addon: Addon): Promise<InstallState> {
    const currentState = store.getState().installStatus[addon.key] as InstallState;

    if (currentState?.status === InstallStatus.DownloadCanceled) {
      setTimeout(
        async () => {
          const status = await this.determineAddonInstallStatus(addon);
          this.setCurrentInstallState(addon, status);
        },
        3_000 - (Date.now() - currentState.timestamp),
      );

      return currentState;
    }

    const status = await this.determineAddonInstallStatus(addon);
    this.setCurrentInstallState(addon, status);

    return status;
  }

  public static getAddonSelectedTrack(addon: Addon): AddonTrack {
    const selectedTrack = store.getState().selectedTracks[addon.key] as AddonTrack;

    if (selectedTrack) {
      return selectedTrack;
    }

    const track = this.defaultTrack(addon);
    this.setCurrentSelectedTrack(addon, track);

    return track;
  }

  private static defaultTrack(addon: Addon): AddonTrack {
    return (
      addon.tracks.find(
        (track) => track.releaseModel.type === 'xplaneEngine' && track.releaseModel.textures === 4096,
      ) ?? addon.tracks[0]
    );
  }

  private static lowestAvailableAbortControllerID(): number {
    for (let i = 0; i < this.abortControllers.length; i++) {
      if (
        !store
          .getState()
          .downloads.map((download) => download.abortControllerID)
          .includes(i)
      ) {
        return i;
      }
    }
  }

  public static async checkForUpdates(addon: Addon): Promise<void> {
    console.log('[InstallManager](checkForUpdates) Checking for updates for ' + addon.key);

    const addonInstallState = store.getState().installStatus[addon.key] ?? { status: InstallStatus.Unknown };

    if (
      InstallStatusCategories.installing.includes(addonInstallState.status) ||
      addonInstallState.status === InstallStatus.Unknown
    ) {
      return;
    }

    this.setCurrentInstallState(addon, await this.determineAddonInstallStatus(addon));
  }

  private static setCurrentInstallState(addon: Addon, installState: InstallState): void {
    store.dispatch(setInstallStatus({ addonKey: addon.key, installState }));
  }

  private static setCurrentSelectedTrack(addon: Addon, track: AddonTrack): void {
    store.dispatch(setSelectedTrack({ addonKey: addon.key, track: track }));
  }

  private static setCurrentlyInstalledTrack(addon: Addon, track: AddonTrack): void {
    store.dispatch(setInstalledTrack({ addonKey: addon.key, installedTrack: track }));
  }

  private static notifyDownload(addon: Addon, successful: boolean): void {
    console.log('[InstallManager](notifyDownload) Requesting notification');

    Notification.requestPermission()
      .then(() => {
        console.log('InstallManager](notifyDownload) Showing notification');

        if (successful) {
          new Notification(`${addon.name} download complete!`, {
            icon: path.join(process.resourcesPath, 'extraResources', 'icon.ico'),
            body: 'Take to the skies!',
          });
        } else {
          new Notification('Download failed!', {
            icon: path.join(process.resourcesPath, 'extraResources', 'icon.ico'),
            body: 'Oops, something went wrong',
          });
        }
      })
      .catch((e) => console.log(e));
  }
}
