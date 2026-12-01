import Head from 'next/head';
import { NextPage } from 'next';
import Section from '../../components/Utils/Section';
import Container from '../../components/Utils/Container';
import Card from '../../components/Projects/Card';
import { links } from '../../constants/links';

const index: NextPage = () => (
    <>
        <Head>
            <title>Projects - A380 for X-Plane</title>
            <meta key="og:title" name="og:title" content="Projects - A380 for X-Plane" />
        </Head>
        <Section theme="dark">
            <Container>
                <h2>Projects</h2>
                <div className="my-4 grid gap-4 lg:grid-cols-2">
                    <Card
                        metaImage="/img/rear_a380x.jpg"
                        metaAlt="A380"
                        title="A380"
                        category="Aircraft"
                        description="The A380 in X-Plane 12 and 11: free and open source, with realistic systems and FMS logic from FlyByWire and thermodynamic engines of our own."
                        downloadURL="/downloads"
                        href="/projects/a380x"
                        direction="vertical"
                    />
                    <Card
                        metaImage="/img/a380x.jpg"
                        metaAlt="Installer"
                        title="Installer"
                        category="Software"
                        description="A small app that installs and updates the A380, with your choice of textures, normal maps, cockpit, cabin and liveries."
                        downloadURL="/downloads"
                        direction="vertical"
                    />
                    <Card
                        title="Source Code"
                        category="Software"
                        description="The plugin, the converter and the installer, all on GitHub under the GPL v3."
                        href={links.github}
                        direction="horizontal"
                    />
                </div>
            </Container>
        </Section>
    </>
);

export default index;
