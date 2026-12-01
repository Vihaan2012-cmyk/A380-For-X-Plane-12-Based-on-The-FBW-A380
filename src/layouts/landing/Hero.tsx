import { ReactNode } from 'react';
import Image from 'next/legacy/image';
import Section from '../../components/Utils/Section';
import Container from '../../components/Utils/Container';
import Button from '../../components/Button/Button';

const BackgroundImage = () => (
    <div className="absolute left-0 top-0 -z-10 h-screen w-screen opacity-90">
        <Image src="/pages/index/bg.png" layout="fill" objectFit="cover" />
    </div>
);

const ButtonGroup = (props: {children: ReactNode}) => (
    <ul className="my-4 flex gap-4">
        {props.children}
    </ul>
);

const Hero = () => (
    <Section className="flex h-screen flex-col justify-center bg-black/50 bg-gradient-to-bl from-primary/30 to-secondary">
        <BackgroundImage />
        <Container className="h-144 justify-center" display="flex flex-col">
            <div className="max-w-prose">
                <h4 className="font-normal leading-4 text-primary">Free and open source</h4>
                <h1 className="my-4 text-7xl font-bold 2xl:text-8xl">A380 for X-Plane</h1>
                <p className="max-w-xl">
                    The A380 in X-Plane 12 and 11, with realistic systems and FMS logic from FlyByWire, thermodynamic engines,
                    and deep systems simulation of our own. Fly it for free, or help build it on GitHub.
                </p>
                <ButtonGroup>
                    <Button theme="primary" link="/downloads">Download</Button>
                    <Button theme="secondary" link="/projects/a380x">Explore the A380</Button>
                </ButtonGroup>
            </div>
        </Container>
    </Section>
);

export default Hero;
