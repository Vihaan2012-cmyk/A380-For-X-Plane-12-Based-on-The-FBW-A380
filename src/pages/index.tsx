import { NextPage } from 'next';
import Head from 'next/head';
import Hero from '../layouts/landing/Hero';
import Installer from '../layouts/landing/Installer';
import Insights from '../layouts/landing/Insights';

const index: NextPage = () => (
    <>
        <Head>
            <meta charSet="utf-8" />

            <meta name="theme-color" content="#1E88FF" />
            <meta name="viewport" content="width=device-width, initial-scale=1" />

            <title>A380 for X-Plane</title>

            <meta
                key="description"
                name="description"
                content="The A380 in X-Plane 12 and 11: free and open source, with realistic systems and FMS logic from FlyByWire, thermodynamic engines and deep systems simulation."
            />
            <meta
                key="og:title"
                name="og:title"
                content="A380 for X-Plane"
            />
            <meta
                key="og:description"
                name="og:description"
                content="The A380 in X-Plane 12 and 11: free and open source, with realistic systems and FMS logic from FlyByWire, thermodynamic engines and deep systems simulation."
            />
            <meta
                key="og:image"
                name="og:image"
                content="/meta/OpenGraph.png"
            />
        </Head>

        <Hero />
        <Installer />
        <Insights />
    </>
);

export default index;
