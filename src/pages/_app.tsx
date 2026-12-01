import type { AppProps } from 'next/app';
import localFont from 'next/font/local';
import '../styles/global.scss';
import Head from 'next/head';
import NavBar from '../components/Navigation/NavBar';
import Footer from '../components/Navigation/Footer';
import ScrollToTopButton from '../components/Button/ScrollToTopButton';

const myFont = localFont({ src: './InterVariable.woff2', variable: '--font-inter' });

const App = ({ Component, pageProps }: AppProps) => (
    <div className={myFont.variable}>
        <Head>
            <meta charSet="utf-8" />

            <link rel="apple-touch-icon" sizes="180x180" href="/meta/apple-touch-icon.png" />
            <link rel="icon" type="image/png" sizes="32x32" href="/meta/favicon-32x32.png" />
            <link rel="icon" type="image/png" sizes="16x16" href="/meta/favicon-16x16.png" />
            <link rel="manifest" href="/meta/site.webmanifest" />
            <link rel="mask-icon" href="/meta/safari-pinned-tab.svg" color="#5bbad5" />
            <meta name="msapplication-TileColor" content="#2b5797" />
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

        <NavBar />
        <Component {...pageProps} />
        <Footer />
        <ScrollToTopButton />
    </div>
);

export default App;
