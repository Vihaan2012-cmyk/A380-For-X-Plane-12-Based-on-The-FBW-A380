import { NextPage } from 'next';
import Head from 'next/head';
import Section from '../../components/Utils/Section';
import Container from '../../components/Utils/Container';
import Button from '../../components/Button/Button';
import { links } from '../../constants/links';

const Platform = (props: { name: string, note: string, label: string, link: string, script?: string }) => (
    <div className="flex flex-col gap-y-2 rounded-lg bg-navy-light p-6">
        <h3>{props.name}</h3>
        <p className="grow text-white/70">{props.note}</p>
        <Button theme="primary" link={props.link}>{props.label}</Button>
        {props.script && (
            <a className="text-sm text-white/60 underline" href={props.script}>
                Or build it from source with the script
            </a>
        )}
    </div>
);

const Downloads: NextPage = () => (
    <>
        <Head>
            <title>Download - A380 for X-Plane</title>
        </Head>
        <Section theme="dark">
            <Container>
                <h4>Ready to fly?</h4>
                <h1 className="text-7xl 2xl:text-8xl">Download</h1>
                <p className="max-w-prose">
                    The installer puts the A380 into your X-Plane folder, lets you choose the textures, normal maps, cockpit, cabin
                    and liveries, and keeps everything up to date, downloading only what changed.
                </p>
            </Container>
        </Section>
        <Section theme="dark" className="pt-0">
            <Container className="grid gap-6 lg:grid-cols-3">
                <Platform name="Windows" note="Windows 10 or 11, 64-bit, with X-Plane 12. It updates itself and the aircraft from then on." label="Download for Windows" link={links.installer_windows} />
                <Platform name="macOS" note="Apple silicon or Intel, macOS 11 or later. Beta: the installer puts in the aircraft with its macOS plugin. Unzip it, then right-click the app and choose Open the first time." label="Download for macOS" link={links.installer_mac} script={links.beta_mac} />
                <Platform name="Linux" note="x86-64 with glibc 2.38 or later (Ubuntu 24.04, Fedora 39, Debian 13). Beta: the installer puts in the aircraft with its Linux plugin. Make the file executable, then run it." label="Download for Linux" link={links.installer_linux} script={links.beta_linux} />
            </Container>
        </Section>
        <Section theme="light">
            <Container className="flex flex-col gap-y-4 text-dark">
                <h2>Every release</h2>
                <p className="max-w-prose">
                    Release notes, the installer and every file it downloads are on GitHub. The installer also has a mirror, so a busy
                    GitHub never stops an install.
                </p>
                <span className="flex gap-4">
                    <Button theme="primary" link={links.releases}>All releases</Button>
                    <Button theme="secondary" link={links.issues}>Report a bug</Button>
                </span>
            </Container>
        </Section>
    </>
);

export default Downloads;
