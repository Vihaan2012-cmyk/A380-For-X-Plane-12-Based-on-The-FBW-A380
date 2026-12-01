import React, { FC, useState } from 'react';
import { AlertModal } from 'renderer/components/Modal/index';
import { Clipboard, ClipboardCheck, ExclamationTriangle } from 'react-bootstrap-icons';
import { clipboard, shell } from 'electron';

const DISCORD_SUPPORT_URL = 'https://github.com/Vihaan2012-cmyk/A380-For-X-Plane-12-Based-on-The-FBW-A380/issues';

export interface ErrorDialogProps {
  error: Error;
  onAcknowledge?: () => void;
}

export const ErrorDialog: FC<ErrorDialogProps> = ({ error, onAcknowledge }) => {
  const handleOpenDiscordSupport = async () => {
    await shell.openExternal(DISCORD_SUPPORT_URL);
  };

  // Error stack to clipboard handling
  const [showCopied, setShowCopied] = useState(false);
  const handleCopy = () => {
    clipboard.writeText(error.stack, 'clipboard');
    setShowCopied(true);
    setTimeout(() => {
      setShowCopied(false);
    }, 1_500);
  };

  return (
    <AlertModal
      title={
        <div className="mb-2.5 flex flex-col items-center gap-y-2.5 fill-current text-utility-red">
          <ExclamationTriangle size={64} />
          <h1 className="modal-title">Error while installing</h1>
        </div>
      }
      bodyText={
        <div className="flex flex-col gap-y-5">
          <div className="flex flex-col">
            <pre className="h-96 overflow-scroll rounded-md bg-gray-800 p-2.5 text-2xl">{error.stack}</pre>
          </div>

          <div className="flex flex-col">
            <p>
              Report it on <a onClick={handleOpenDiscordSupport}>GitHub</a> with the error message:
            </p>
            <div className="relative flex w-full items-center justify-center rounded-md border-2 border-gray-800 p-3.5 text-center text-3xl">
              {showCopied ? (
                <>
                  <span className="font-mono text-utility-green">Copied!</span>
                  <div className="absolute right-3">
                    <span className="flex items-center gap-x-2.5">
                      <ClipboardCheck
                        className="cursor-pointer transition-colors duration-200"
                        size={24}
                        onClick={handleCopy}
                      />
                    </span>
                  </div>
                </>
              ) : (
                <>
                  <span className="font-mono">Copy error message to clipboard</span>
                  <div className="absolute right-3">
                    <span className="flex items-center gap-x-2.5">
                      <Clipboard
                        className="cursor-pointer text-gray-500 transition-colors duration-200 hover:text-gray-300"
                        size={24}
                        onClick={handleCopy}
                      />
                    </span>
                  </div>
                </>
              )}
            </div>
          </div>
        </div>
      }
      acknowledgeText="Dismiss"
      onAcknowledge={onAcknowledge}
    />
  );
};
